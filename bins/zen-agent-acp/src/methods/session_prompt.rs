use agent_client_protocol::schema::v1::{
    ContentBlock, ContentChunk, PromptRequest, PromptResponse, SessionUpdate, StopReason,
    TextContent,
};
use async_trait::async_trait;
use tokio::time::{timeout, timeout_at, Instant};
use uuid::Uuid;
use zen_agent_client::RuntimeEventSnapshot;

use crate::{
    approval_projection::{ApprovalCorrelation, ApprovalResolutionCoordinator, ResolutionAction},
    error::{BridgeError, BridgeErrorKind},
    map::{
        content::map_content_blocks,
        events::{map_zen_event, MappedZenEvent, ToolProjectionEvent},
        tool_calls::map_projection_action,
    },
    permission::{
        effective_permission_deadline, AcpPermissionPort, PendingPermissionSnapshot,
        PermissionDecision, PermissionIdentity, PermissionLifecycle, PermissionSelection,
    },
    session_runtime::{AcpSessionRegistry, TerminalClaim, TerminalClaimOutcome},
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

#[allow(
    clippy::too_many_arguments,
    reason = "The independently injected session, turn, permission, and update ports are protocol boundaries."
)]
pub async fn run_prompt_turn(
    request_id: String,
    request: PromptRequest,
    registry: &AcpSessionRegistry,
    sessions: &dyn ZenSessionPort,
    turns: &dyn ZenTurnPort,
    permissions: &dyn AcpPermissionPort,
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
            permissions,
            updates,
            config,
        ),
    )
    .await
    .map_err(|_| BridgeError::new(BridgeErrorKind::Internal, "acp.prompt.timeout"))
    .and_then(|result| result);

    let result = match result {
        Err(error)
            if error.public_code() == "acp.prompt.timeout"
                && matches!(
                    current_turn_state(registry, &acp_session_id).await,
                    Ok(TurnState::CancelRequested | TurnState::Cancelling)
                ) =>
        {
            Err(BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "acp.cancel.quiescence_failed",
            ))
        }
        other => other,
    };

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
    permissions: &dyn AcpPermissionPort,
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
            permissions,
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
                    let code = if matches!(
                        approval.decision(),
                        PermissionDecision::ApproveOnce | PermissionDecision::ApproveSession
                    ) {
                        "acp.permission.approve_event_timeout"
                    } else {
                        "acp.permission.deny_event_timeout"
                    };
                    registry.record_permission_timeout(code).await;
                    return Err(BridgeError::new(BridgeErrorKind::SessionConflict, code));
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
                permissions,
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
    permissions: &dyn AcpPermissionPort,
    updates: &dyn AcpUpdatePort,
    config: TurnRuntimeConfig,
    sequence: &mut SequenceTracker,
    ledger: &mut ToolProjectionLedger,
    pending_approval: &mut Option<ApprovalResolutionCoordinator>,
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
            match registry
                .claim_terminal(acp_session_id, TerminalClaim::Completed)
                .await?
            {
                TerminalClaimOutcome::Won => {
                    registry
                        .finalize_terminal_delivery(acp_session_id, TurnState::Completed)
                        .await?;
                    Ok(Some(PromptResponse::new(StopReason::EndTurn)))
                }
                TerminalClaimOutcome::Lost(_) => Ok(None),
            }
        }
        MappedZenEvent::RecoveryProgress { message, .. } => {
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(
                        TextContent::new(message),
                    ))),
                )
                .await?;
            Ok(None)
        }
        MappedZenEvent::Failed { message, .. } => {
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(
                        TextContent::new(message),
                    ))),
                )
                .await?;
            match registry
                .claim_terminal(acp_session_id, TerminalClaim::Refused)
                .await?
            {
                TerminalClaimOutcome::Won => {
                    registry
                        .finalize_terminal_delivery(acp_session_id, TurnState::Refused)
                        .await?;
                    Ok(Some(PromptResponse::new(StopReason::Refusal)))
                }
                TerminalClaimOutcome::Lost(_) => Ok(None),
            }
        }
        MappedZenEvent::Interrupted {
            message,
            partial_text,
            partial_output_preserved,
            ..
        } => {
            if partial_output_preserved && !partial_text.is_empty() {
                updates
                    .send_update_acked(
                        acp_session_id,
                        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                            TextContent::new(partial_text),
                        ))),
                    )
                    .await?;
            }
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(
                        TextContent::new(message),
                    ))),
                )
                .await?;
            match registry
                .claim_terminal(acp_session_id, TerminalClaim::Refused)
                .await?
            {
                TerminalClaimOutcome::Won => {
                    registry
                        .finalize_terminal_delivery(acp_session_id, TurnState::Refused)
                        .await?;
                    Ok(Some(PromptResponse::new(StopReason::Refusal)))
                }
                TerminalClaimOutcome::Lost(_) => Ok(None),
            }
        }
        MappedZenEvent::TurnCancelled {
            sequence,
            session_id,
            cancel_request_id,
            ..
        } => {
            let session = registry
                .get_by_acp(acp_session_id)
                .await
                .ok_or_else(state_conflict)?;
            if session.zen_session_id != session_id {
                return Err(BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.cancel.identity_mismatch",
                ));
            }
            match registry
                .claim_terminal(
                    acp_session_id,
                    TerminalClaim::Cancelled { cancel_request_id },
                )
                .await?
            {
                TerminalClaimOutcome::Won => {
                    if let Err(error) = send_projection_actions_acked(
                        acp_session_id,
                        ledger.terminalize_cancelled(sequence),
                        updates,
                    )
                    .await
                    {
                        registry.record_cancel_writer_failure().await;
                        registry
                            .quarantine_session(acp_session_id, "acp.cancel.writer_failed")
                            .await?;
                        return Err(error);
                    }
                    registry
                        .finalize_terminal_delivery(acp_session_id, TurnState::Cancelled)
                        .await?;
                    Ok(Some(PromptResponse::new(StopReason::Cancelled)))
                }
                TerminalClaimOutcome::Lost(_) => {
                    registry.record_cancel_stale_event().await;
                    Ok(None)
                }
            }
        }
        MappedZenEvent::ApprovalRequired {
            approval_request_id,
            turn_id: event_turn_id,
            tool_call_id,
            expires_at,
            ..
        } => {
            // This marker is emitted only for server-sealed R2 requests whose
            // legal scopes are exactly Once + Session. It grants no authority;
            // the deciding/consuming service validates scope and actor again.
            let session_allowed = serde_json::from_str::<serde_json::Value>(&event.payload_json)
                .ok()
                .is_some_and(|payload| {
                    payload
                        .get("reason")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|reason| {
                            reason
                                .split(',')
                                .any(|code| code == "policy_tool_session_program")
                        })
                        && payload
                            .get("sandbox_profile_name")
                            .and_then(serde_json::Value::as_str)
                            == Some("docker")
                });
            let session = registry
                .get_by_acp(acp_session_id)
                .await
                .ok_or_else(state_conflict)?;
            let zen_session_id = session.zen_session_id.clone();
            let in_flight = session.in_flight.ok_or_else(state_conflict)?;
            let current = in_flight.state;
            if current != TurnState::Streaming
                || !registry
                    .transition_turn(acp_session_id, current, TurnState::AwaitingPermission)
                    .await?
            {
                return Err(state_conflict());
            }
            let identity = PermissionIdentity {
                acp_session_id: acp_session_id.to_owned(),
                zen_session_id,
                turn_id: event_turn_id.clone(),
                tool_call_id: tool_call_id.clone(),
                approval_request_id: approval_request_id.clone(),
                decision_request_id: Uuid::new_v4().to_string(),
                cleanup_request_id: Uuid::new_v4().to_string(),
            };
            let remaining = in_flight
                .terminal_deadline
                .saturating_duration_since(std::time::Instant::now());
            let permission_now = Instant::now();
            let deadline = effective_permission_deadline(
                permission_now,
                time::OffsetDateTime::now_utc(),
                expires_at.as_deref(),
                permission_now + remaining,
                config.permission_response_timeout,
            )?;
            registry
                .register_pending_permission(PendingPermissionSnapshot {
                    identity: identity.clone(),
                    deadline,
                    resume_state: current,
                    lifecycle: PermissionLifecycle::Registered,
                    selected: None,
                })
                .await?;
            let display_context =
                crate::permission::approval_display_context_from_payload_json(&event.payload_json);
            let decision = match async {
                let waiter = permissions
                    .send_permission_request(
                        crate::permission::build_permission_request_with_session_and_context(
                            &identity,
                            session_allowed,
                            display_context.as_ref(),
                        )?,
                    )
                    .await?;
                registry
                    .mark_permission_request_written(acp_session_id)
                    .await?;
                let Some(response) =
                    wait_for_permission_or_cancelled(waiter, deadline, registry, acp_session_id)
                        .await?
                else {
                    return Ok(None);
                };
                let decision = crate::permission::decode_permission_response_with_session(
                    response,
                    session_allowed,
                )?;
                match registry
                    .select_permission_decision(acp_session_id, decision)
                    .await?
                {
                    PermissionSelection::Won | PermissionSelection::Duplicate => Ok(Some(decision)),
                    PermissionSelection::Conflict => Err(BridgeError::new(
                        BridgeErrorKind::SessionConflict,
                        "acp.permission.response_conflict",
                    )),
                }
            }
            .await
            {
                Ok(Some(decision)) => decision,
                Ok(None) => return Ok(None),
                Err(error) => {
                    if error.public_code() == "acp.permission.timeout" {
                        registry
                            .record_permission_timeout(error.public_code())
                            .await;
                    }
                    match cleanup_permission(registry, turns, acp_session_id, deadline, config)
                        .await
                    {
                        Ok(_) => return Err(error),
                        Err(cleanup_error) => return Err(cleanup_error),
                    }
                }
            };
            if !registry
                .transition_turn(
                    acp_session_id,
                    TurnState::AwaitingPermission,
                    TurnState::SubmittingPermissionDecision,
                )
                .await?
            {
                if is_cancel_state(current_turn_state(registry, acp_session_id).await?) {
                    return Ok(None);
                }
                return Err(state_conflict());
            }
            let input = decision_input(&identity, decision);
            let reply = respond_with_retry(turns, &input, config).await?;
            validate_decision_reply(&input, &reply)?;
            registry
                .mark_permission_decision_submitted(acp_session_id)
                .await?;
            *pending_approval = Some(ApprovalResolutionCoordinator::new_confirmed(
                ApprovalCorrelation {
                    approval_request_id,
                    turn_id: event_turn_id,
                    tool_call_id,
                },
                decision,
                Instant::now() + config.approval_confirm_timeout,
            ));
            Ok(None)
        }
        MappedZenEvent::ApprovalResolved {
            approval_request_id,
            turn_id: event_turn_id,
            tool_call_id,
            resolution,
            ..
        } => {
            let Some(approval) = pending_approval.as_mut() else {
                if is_cancel_state(current_turn_state(registry, acp_session_id).await?) {
                    return Ok(None);
                }
                return Err(BridgeError::new(
                    BridgeErrorKind::Internal,
                    "acp.permission.resolution_mismatch",
                ));
            };
            let action = approval.observe_resolved(
                &approval_request_id,
                &event_turn_id,
                &tool_call_id,
                resolution,
                event.sequence_no,
            )?;
            if is_cancel_state(current_turn_state(registry, acp_session_id).await?) {
                registry
                    .mark_permission_resolution_confirmed(acp_session_id)
                    .await?;
                registry.clear_pending_permission(acp_session_id).await?;
                *pending_approval = None;
                return Ok(None);
            }
            match action {
                ResolutionAction::Resume => {
                    registry
                        .mark_permission_resolution_confirmed(acp_session_id)
                        .await?;
                    registry.clear_pending_permission(acp_session_id).await?;
                    ledger.mark_approved_gate_nonblocking(&tool_call_id);
                    *pending_approval = None;
                    Ok(None)
                }
                ResolutionAction::EmitDenied { sequence } => {
                    if !registry
                        .transition_turn(
                            acp_session_id,
                            TurnState::SubmittingPermissionDecision,
                            TurnState::DenyingApproval,
                        )
                        .await?
                    {
                        return Err(state_conflict());
                    }
                    registry
                        .mark_permission_deny_confirmed(acp_session_id)
                        .await?;
                    emit_synthetic_denied_acked(
                        acp_session_id,
                        sequence,
                        &tool_call_id,
                        ledger,
                        updates,
                    )
                    .await?;
                    approval.mark_synthetic_terminal_acked(&tool_call_id)?;
                    Ok(Some(
                        finish_refusal(acp_session_id, registry, approval).await?,
                    ))
                }
                ResolutionAction::AlreadyTerminal => {
                    if !registry
                        .transition_turn(
                            acp_session_id,
                            TurnState::SubmittingPermissionDecision,
                            TurnState::DenyingApproval,
                        )
                        .await?
                    {
                        return Err(state_conflict());
                    }
                    registry
                        .mark_permission_deny_confirmed(acp_session_id)
                        .await?;
                    Ok(Some(
                        finish_refusal(acp_session_id, registry, approval).await?,
                    ))
                }
            }
        }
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
                }
            }
            Ok(None)
        }
        MappedZenEvent::Skill { projection, .. } => {
            let content = ContentBlock::Text(TextContent::new(projection.safe_summary));
            let meta = serde_json::Map::from_iter([(
                "zen.skills.event".to_owned(),
                serde_json::json!(projection),
            )]);
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentThoughtChunk(ContentChunk::new(content).meta(meta)),
                )
                .await?;
            Ok(None)
        }
        MappedZenEvent::ProcessProgress { projection, .. }
        | MappedZenEvent::ProcessFinished { projection, .. } => {
            let content = ContentBlock::Text(TextContent::new(projection.summary.clone()));
            let meta = serde_json::Map::from_iter([(
                "zen.process.event".to_owned(),
                serde_json::json!(projection),
            )]);
            updates
                .send_update_acked(
                    acp_session_id,
                    SessionUpdate::AgentThoughtChunk(ContentChunk::new(content).meta(meta)),
                )
                .await?;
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
        "TurnCancelled" => "TurnCancelled",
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
    approval: &ApprovalResolutionCoordinator,
) -> Result<PromptResponse, BridgeError> {
    if !approval.ready_to_refuse() {
        return Err(state_conflict());
    }
    match registry
        .claim_terminal(acp_session_id, TerminalClaim::Refused)
        .await?
    {
        TerminalClaimOutcome::Won => {
            registry
                .finalize_terminal_delivery(acp_session_id, TurnState::Refused)
                .await?;
            Ok(PromptResponse::new(StopReason::Refusal))
        }
        TerminalClaimOutcome::Lost(_) => Err(state_conflict()),
    }
}

fn decision_input(
    identity: &PermissionIdentity,
    decision: PermissionDecision,
) -> ApprovalDecisionInput {
    let (decision, note, approval_scope) = match decision {
        PermissionDecision::ApproveOnce => (
            "approve",
            "acp_allow_once",
            zen_agent_client::ApprovalScopeSnapshot::Once,
        ),
        PermissionDecision::ApproveSession => (
            "approve",
            "acp_allow_session_configuration",
            zen_agent_client::ApprovalScopeSnapshot::Session,
        ),
        PermissionDecision::RejectOnce => (
            "deny",
            "acp_reject_once",
            zen_agent_client::ApprovalScopeSnapshot::Once,
        ),
    };
    ApprovalDecisionInput {
        approval_scope,
        approval_request_id: identity.approval_request_id.clone(),
        zen_session_id: identity.zen_session_id.clone(),
        turn_id: identity.turn_id.clone(),
        tool_call_id: identity.tool_call_id.clone(),
        request_id: identity.decision_request_id.clone(),
        decision: decision.into(),
        note: note.into(),
    }
}

fn validate_decision_reply(
    input: &ApprovalDecisionInput,
    reply: &zen_agent_client::ApprovalResponseSnapshot,
) -> Result<(), BridgeError> {
    if input.approval_scope == zen_agent_client::ApprovalScopeSnapshot::Session {
        if input.decision != "approve" || reply.effective_scope != input.approval_scope {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.permission.scope_mismatch",
            ));
        }
    } else {
        crate::permission::validate_acp_effective_scope(reply.effective_scope)?;
    }
    let expected_state = if input.decision == "approve" {
        "approved"
    } else {
        "denied"
    };
    if reply.approval_request_id != input.approval_request_id
        || reply.session_id != input.zen_session_id
        || reply.turn_id != input.turn_id
        || reply.tool_call_id != input.tool_call_id
        || reply.request_id != input.request_id
        || !reply.approval_state.eq_ignore_ascii_case(expected_state)
    {
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.permission.decision_unconfirmed",
        ));
    }
    Ok(())
}

async fn respond_with_retry(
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
            Ok(reply) => {
                validate_decision_reply(input, &reply)?;
                return Ok(reply);
            }
            Err(error) if attempt == 0 && error.is_retryable_service_unavailable() => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("bounded approval loop returns on the second attempt")
}

pub(crate) async fn cleanup_permission(
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    acp_session_id: &str,
    deadline: Instant,
    config: TurnRuntimeConfig,
) -> Result<bool, BridgeError> {
    if !registry.claim_permission_cleanup(acp_session_id).await? {
        return Ok(false);
    }
    let pending = registry
        .pending_permission(acp_session_id)
        .await
        .ok_or_else(|| {
            BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.not_pending",
            )
        })?;
    let input = ApprovalDecisionInput {
        approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
        approval_request_id: pending.identity.approval_request_id,
        zen_session_id: pending.identity.zen_session_id,
        turn_id: pending.identity.turn_id,
        tool_call_id: pending.identity.tool_call_id,
        request_id: pending.identity.cleanup_request_id,
        decision: "deny".into(),
        note: "acp_permission_fail_closed".into(),
    };
    let reply = respond_with_retry_until(turns, input.clone(), config, deadline).await?;
    validate_decision_reply(&input, &reply).map_err(|_| {
        BridgeError::new(BridgeErrorKind::Internal, "acp.permission.deny_unconfirmed")
    })?;
    registry
        .mark_permission_deny_confirmed(acp_session_id)
        .await?;
    Ok(true)
}

async fn respond_with_retry_until(
    turns: &dyn ZenTurnPort,
    input: ApprovalDecisionInput,
    config: TurnRuntimeConfig,
    deadline: Instant,
) -> Result<zen_agent_client::ApprovalResponseSnapshot, BridgeError> {
    for attempt in 0..2 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.cleanup_timeout",
            ));
        }
        let result = timeout(
            remaining.min(config.approval_rpc_timeout),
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
    unreachable!("bounded cleanup retry loop returns on the second attempt")
}

fn state_conflict() -> BridgeError {
    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.turn.state_conflict")
}

async fn current_turn_state(
    registry: &AcpSessionRegistry,
    acp_session_id: &str,
) -> Result<TurnState, BridgeError> {
    registry
        .get_by_acp(acp_session_id)
        .await
        .and_then(|session| session.in_flight)
        .map(|turn| turn.state)
        .ok_or_else(state_conflict)
}

async fn wait_for_permission_or_cancelled(
    waiter: crate::permission::PermissionResponseWaiter,
    deadline: Instant,
    registry: &AcpSessionRegistry,
    acp_session_id: &str,
) -> Result<Option<agent_client_protocol::schema::v1::RequestPermissionResponse>, BridgeError> {
    let mut response = Box::pin(waiter.wait(deadline));
    loop {
        tokio::select! {
            result = &mut response => return result.map(Some),
            _ = tokio::time::sleep(std::time::Duration::from_millis(5)) => {
                if matches!(current_turn_state(registry, acp_session_id).await?, TurnState::CancelRequested | TurnState::Cancelling) {
                    return Ok(None);
                }
            }
        }
    }
}

fn is_cancel_state(state: TurnState) -> bool {
    matches!(
        state,
        TurnState::CancelRequested | TurnState::Cancelling | TurnState::Cancelled
    )
}
