use std::{collections::HashMap, path::PathBuf, sync::Arc};

use tokio::sync::RwLock;

use crate::cancel::{CancelIdentity, CancelRpcDisposition};
use crate::error::{BridgeError, BridgeErrorKind};
use crate::permission::{
    PendingPermissionSnapshot, PermissionDecision, PermissionIdentity, PermissionLifecycle,
    PermissionSelection,
};
use crate::turn::{InFlightTurn, TurnState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionHealth {
    Ready,
    Busy,
    Quarantined { reason_code: &'static str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionHealth {
    Healthy,
    Quarantined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelStartOutcome {
    Dispatch(CancelIdentity),
    Duplicate(CancelIdentity),
    NoActiveTurn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalClaim {
    Completed,
    Refused,
    Cancelled { cancel_request_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalClaimOutcome {
    Won,
    Lost(TurnState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToolProjectionDiagnosticSnapshot {
    pub failure_count: u64,
    pub wrong_turn_count: u64,
    pub last_reason_code: Option<&'static str>,
    pub last_sequence: Option<u64>,
    pub last_event_kind: Option<&'static str>,
    pub last_projection_bytes: usize,
    pub last_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermissionDiagnosticSnapshot {
    pub timeout_count: u64,
    pub late_response_count: u64,
    pub conflict_count: u64,
    pub cleanup_count: u64,
    pub last_reason_code: Option<&'static str>,
}

/// Bounded cancellation observability.  Deliberately contains no request
/// payload, RPC message, prompt text, tool output, or filesystem path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CancelDiagnosticSnapshot {
    pub no_active_count: u64,
    pub duplicate_count: u64,
    pub stale_event_count: u64,
    pub rpc_failure_count: u64,
    pub writer_failure_count: u64,
    pub last_reason_code: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpSessionState {
    pub acp_session_id: String,
    pub zen_session_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub cursor: u64,
    pub health: SessionHealth,
    pub in_flight: Option<InFlightTurn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanedZenSession {
    pub zen_session_id: String,
    pub reason_code: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApprovalShutdown {
    pub acp_session_id: String,
    pub approval_request_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownSnapshot {
    pub in_flight: Vec<AcpSessionState>,
    pub pending_permissions: Vec<PendingPermissionSnapshot>,
    pub pending_approvals: Vec<PendingApprovalShutdown>,
}

#[derive(Debug, Clone)]
struct PendingPermissionEntry {
    snapshot: PendingPermissionSnapshot,
    cleanup_claimed: bool,
}
#[derive(Debug)]
struct RegistryState {
    by_acp: HashMap<String, AcpSessionState>,
    acp_by_zen: HashMap<String, String>,
    health: ConnectionHealth,
    orphan: Option<OrphanedZenSession>,
    tool_projection_diagnostics: ToolProjectionDiagnosticSnapshot,
    permission_diagnostics: PermissionDiagnosticSnapshot,
    cancel_diagnostics: CancelDiagnosticSnapshot,
    accepting: bool,
    pending_permissions: HashMap<String, PendingPermissionEntry>,
}

#[derive(Debug, Clone)]
pub struct AcpSessionRegistry {
    max_sessions: usize,
    state: Arc<RwLock<RegistryState>>,
}

impl AcpSessionRegistry {
    pub fn new(max_sessions: usize) -> Self {
        Self {
            max_sessions,
            state: Arc::new(RwLock::new(RegistryState {
                by_acp: HashMap::new(),
                acp_by_zen: HashMap::new(),
                health: ConnectionHealth::Healthy,
                orphan: None,
                tool_projection_diagnostics: ToolProjectionDiagnosticSnapshot::default(),
                permission_diagnostics: PermissionDiagnosticSnapshot::default(),
                cancel_diagnostics: CancelDiagnosticSnapshot::default(),
                accepting: true,
                pending_permissions: HashMap::new(),
            })),
        }
    }

    pub async fn ensure_accepting(&self) -> Result<(), BridgeError> {
        let state = self.state.read().await;
        if !state.accepting {
            return Err(BridgeError::new(
                BridgeErrorKind::TransportClosed,
                "acp.connection.closing",
            ));
        }
        if state.health == ConnectionHealth::Quarantined {
            return Err(BridgeError::new(
                BridgeErrorKind::Quarantined,
                "acp.connection.quarantined",
            ));
        }
        if state.by_acp.len() >= self.max_sessions {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionCapacity,
                "acp.session.capacity",
            ));
        }
        Ok(())
    }

    pub async fn insert(&self, session: AcpSessionState) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        if !state.accepting {
            return Err(BridgeError::new(
                BridgeErrorKind::TransportClosed,
                "acp.connection.closing",
            ));
        }
        if state.health == ConnectionHealth::Quarantined {
            return Err(BridgeError::new(
                BridgeErrorKind::Quarantined,
                "acp.connection.quarantined",
            ));
        }
        if state.by_acp.len() >= self.max_sessions {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionCapacity,
                "acp.session.capacity",
            ));
        }
        if state.by_acp.contains_key(&session.acp_session_id)
            || state.acp_by_zen.contains_key(&session.zen_session_id)
        {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.session.mapping_conflict",
            ));
        }

        state.acp_by_zen.insert(
            session.zen_session_id.clone(),
            session.acp_session_id.clone(),
        );
        state.by_acp.insert(session.acp_session_id.clone(), session);
        Ok(())
    }

    pub async fn get_by_acp(&self, acp_session_id: &str) -> Option<AcpSessionState> {
        self.state.read().await.by_acp.get(acp_session_id).cloned()
    }

    pub async fn get_acp_id_by_zen(&self, zen_session_id: &str) -> Option<String> {
        self.state
            .read()
            .await
            .acp_by_zen
            .get(zen_session_id)
            .cloned()
    }

    pub async fn len(&self) -> usize {
        self.state.read().await.by_acp.len()
    }

    pub async fn is_empty(&self) -> bool {
        self.state.read().await.by_acp.is_empty()
    }

    pub async fn connection_health(&self) -> ConnectionHealth {
        self.state.read().await.health
    }

    pub async fn orphan(&self) -> Option<OrphanedZenSession> {
        self.state.read().await.orphan.clone()
    }

    pub async fn record_orphan_and_quarantine(
        &self,
        zen_session_id: impl Into<String>,
        reason_code: &'static str,
    ) {
        let mut state = self.state.write().await;
        state.health = ConnectionHealth::Quarantined;
        state.orphan = Some(OrphanedZenSession {
            zen_session_id: zen_session_id.into(),
            reason_code,
        });
    }

    pub async fn begin_turn(
        &self,
        acp_session_id: &str,
        turn: InFlightTurn,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        if !state.accepting {
            return Err(BridgeError::new(
                BridgeErrorKind::TransportClosed,
                "acp.connection.closing",
            ));
        }
        let session = state.by_acp.get_mut(acp_session_id).ok_or_else(|| {
            BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
        })?;
        match session.health {
            SessionHealth::Ready if session.in_flight.is_none() => {
                session.health = SessionHealth::Busy;
                session.in_flight = Some(turn);
                Ok(())
            }
            SessionHealth::Quarantined { .. } => Err(BridgeError::new(
                BridgeErrorKind::Quarantined,
                "acp.session.quarantined",
            )),
            SessionHealth::Ready | SessionHealth::Busy => Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.session.busy",
            )),
        }
    }

    pub async fn transition_turn(
        &self,
        acp_session_id: &str,
        expected: TurnState,
        next: TurnState,
    ) -> Result<bool, BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        let Some(turn) = session.in_flight.as_mut() else {
            return Ok(false);
        };
        if turn.state != expected {
            return Ok(false);
        }
        turn.state = next;
        Ok(true)
    }

    pub async fn advance_cursor(
        &self,
        acp_session_id: &str,
        sequence: u64,
    ) -> Result<bool, BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        if sequence <= session.cursor {
            return Ok(false);
        }
        session.cursor = sequence;
        if let Some(turn) = session.in_flight.as_mut() {
            turn.last_sequence = Some(sequence);
        }
        Ok(true)
    }

    pub async fn begin_cancel(
        &self,
        acp_session_id: &str,
    ) -> Result<CancelStartOutcome, BridgeError> {
        let mut state = self.state.write().await;
        if state
            .by_acp
            .get(acp_session_id)
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
            })?
            .in_flight
            .is_none()
        {
            state.cancel_diagnostics.no_active_count =
                state.cancel_diagnostics.no_active_count.saturating_add(1);
            return Ok(CancelStartOutcome::NoActiveTurn);
        }
        let outcome = {
            let session = get_session_mut(&mut state, acp_session_id)?;
            let zen_session_id = session.zen_session_id.clone();
            let turn = session.in_flight.as_mut().expect("in-flight prechecked");
            match turn.state {
                TurnState::Submitting
                | TurnState::Streaming
                | TurnState::AwaitingPermission
                | TurnState::SubmittingPermissionDecision
                | TurnState::DenyingApproval => {
                    let identity =
                        CancelIdentity::new(acp_session_id, &zen_session_id, &turn.turn_id);
                    turn.cancel_request_id = Some(identity.cancel_request_id.clone());
                    turn.state = TurnState::CancelRequested;
                    CancelStartOutcome::Dispatch(identity)
                }
                TurnState::CancelRequested | TurnState::Cancelling => {
                    let cancel_request_id = turn.cancel_request_id.clone().ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorKind::SessionConflict,
                            "acp.cancel.identity_missing",
                        )
                    })?;
                    CancelStartOutcome::Duplicate(CancelIdentity {
                        acp_session_id: acp_session_id.to_owned(),
                        zen_session_id,
                        turn_id: turn.turn_id.clone(),
                        cancel_request_id,
                    })
                }
                TurnState::Completed
                | TurnState::Refused
                | TurnState::Cancelled
                | TurnState::Failed => CancelStartOutcome::NoActiveTurn,
            }
        };
        match outcome {
            CancelStartOutcome::Duplicate(_) => {
                state.cancel_diagnostics.duplicate_count =
                    state.cancel_diagnostics.duplicate_count.saturating_add(1);
            }
            CancelStartOutcome::NoActiveTurn => {
                state.cancel_diagnostics.no_active_count =
                    state.cancel_diagnostics.no_active_count.saturating_add(1);
            }
            CancelStartOutcome::Dispatch(_) => {}
        }
        Ok(outcome)
    }

    pub async fn mark_cancel_rpc_disposition(
        &self,
        acp_session_id: &str,
        identity: &CancelIdentity,
        _disposition: CancelRpcDisposition,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        let zen_session_id = session.zen_session_id.clone();
        let turn = session
            .in_flight
            .as_mut()
            .ok_or_else(cancel_state_conflict)?;
        validate_cancel_identity(acp_session_id, &zen_session_id, turn, identity)?;
        match turn.state {
            TurnState::CancelRequested => turn.state = TurnState::Cancelling,
            state if is_terminal(state) => {}
            _ => return Err(cancel_state_conflict()),
        }
        Ok(())
    }

    pub async fn claim_terminal(
        &self,
        acp_session_id: &str,
        claim: TerminalClaim,
    ) -> Result<TerminalClaimOutcome, BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        let turn = session.in_flight.as_mut().ok_or_else(turn_state_conflict)?;
        if is_terminal(turn.state) {
            return Ok(TerminalClaimOutcome::Lost(turn.state));
        }
        let terminal = match claim {
            TerminalClaim::Completed => TurnState::Completed,
            TerminalClaim::Refused => TurnState::Refused,
            TerminalClaim::Cancelled { cancel_request_id } => {
                if turn.cancel_request_id.as_deref() != Some(cancel_request_id.as_str()) {
                    return Err(BridgeError::new(
                        BridgeErrorKind::SessionConflict,
                        "acp.cancel.identity_mismatch",
                    ));
                }
                TurnState::Cancelled
            }
        };
        turn.state = terminal;
        Ok(TerminalClaimOutcome::Won)
    }

    pub async fn finalize_terminal_delivery(
        &self,
        acp_session_id: &str,
        terminal: TurnState,
    ) -> Result<(), BridgeError> {
        if !matches!(
            terminal,
            TurnState::Completed | TurnState::Refused | TurnState::Cancelled
        ) {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.turn.invalid_terminal",
            ));
        }
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        if !matches!(session.in_flight.as_ref(), Some(turn) if turn.state == terminal) {
            return Err(turn_state_conflict());
        }
        session.in_flight = None;
        session.health = SessionHealth::Ready;
        state.pending_permissions.remove(acp_session_id);
        Ok(())
    }

    pub async fn fail_cancel(
        &self,
        acp_session_id: &str,
        reason_code: &'static str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        let turn = session
            .in_flight
            .as_mut()
            .ok_or_else(cancel_state_conflict)?;
        match turn.state {
            TurnState::CancelRequested | TurnState::Cancelling => {
                turn.state = TurnState::Failed;
                session.health = SessionHealth::Quarantined { reason_code };
                state.cancel_diagnostics.rpc_failure_count =
                    state.cancel_diagnostics.rpc_failure_count.saturating_add(1);
                state.cancel_diagnostics.last_reason_code = Some(reason_code);
            }
            state if is_terminal(state) => {}
            _ => return Err(cancel_state_conflict()),
        }
        Ok(())
    }

    pub async fn record_cancel_stale_event(&self) {
        let mut state = self.state.write().await;
        state.cancel_diagnostics.stale_event_count =
            state.cancel_diagnostics.stale_event_count.saturating_add(1);
        state.cancel_diagnostics.last_reason_code = Some("acp.cancel.stale_event");
    }

    pub async fn record_cancel_writer_failure(&self) {
        let mut state = self.state.write().await;
        state.cancel_diagnostics.writer_failure_count = state
            .cancel_diagnostics
            .writer_failure_count
            .saturating_add(1);
        state.cancel_diagnostics.last_reason_code = Some("acp.cancel.writer_failed");
    }

    pub async fn cancel_diagnostics(&self) -> CancelDiagnosticSnapshot {
        self.state.read().await.cancel_diagnostics
    }

    pub async fn record_tool_projection_failure(
        &self,
        reason_code: &'static str,
        sequence: u64,
        event_kind: &'static str,
        projection_bytes: usize,
        truncated: bool,
    ) {
        let mut state = self.state.write().await;
        let d = &mut state.tool_projection_diagnostics;
        d.failure_count = d.failure_count.saturating_add(1);
        d.last_reason_code = Some(reason_code);
        d.last_sequence = Some(sequence);
        d.last_event_kind = Some(event_kind);
        d.last_projection_bytes = projection_bytes;
        d.last_truncated = truncated;
    }

    pub async fn record_wrong_turn(&self) {
        let mut state = self.state.write().await;
        state.tool_projection_diagnostics.wrong_turn_count = state
            .tool_projection_diagnostics
            .wrong_turn_count
            .saturating_add(1);
    }

    pub async fn tool_projection_diagnostics(&self) -> ToolProjectionDiagnosticSnapshot {
        self.state.read().await.tool_projection_diagnostics
    }

    pub async fn permission_diagnostics(&self) -> PermissionDiagnosticSnapshot {
        self.state.read().await.permission_diagnostics
    }

    pub async fn record_permission_timeout(&self, reason_code: &'static str) {
        let mut state = self.state.write().await;
        state.permission_diagnostics.timeout_count =
            state.permission_diagnostics.timeout_count.saturating_add(1);
        state.permission_diagnostics.last_reason_code = Some(reason_code);
    }

    pub async fn record_permission_late_response(&self, reason_code: &'static str) {
        let mut state = self.state.write().await;
        state.permission_diagnostics.late_response_count = state
            .permission_diagnostics
            .late_response_count
            .saturating_add(1);
        state.permission_diagnostics.last_reason_code = Some(reason_code);
    }

    pub async fn mark_submit_confirmed(
        &self,
        acp_session_id: &str,
    ) -> Result<TurnState, BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        let turn = session.in_flight.as_mut().ok_or_else(|| {
            BridgeError::new(BridgeErrorKind::SessionConflict, "acp.turn.state_conflict")
        })?;
        match turn.state {
            TurnState::Submitting => {
                turn.state = TurnState::Streaming;
                Ok(TurnState::Streaming)
            }
            TurnState::CancelRequested | TurnState::Cancelling => Ok(turn.state),
            _ => Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.turn.state_conflict",
            )),
        }
    }
    pub async fn begin_closing(&self) -> bool {
        let mut state = self.state.write().await;
        if !state.accepting {
            return false;
        }
        state.accepting = false;
        true
    }

    pub async fn register_pending_approval(
        &self,
        approval: PendingApprovalShutdown,
    ) -> Result<(), BridgeError> {
        let zen_session_id = self
            .get_by_acp(&approval.acp_session_id)
            .await
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
            })?
            .zen_session_id;
        let approval_request_id = approval.approval_request_id;
        self.register_pending_permission(PendingPermissionSnapshot {
            identity: PermissionIdentity {
                acp_session_id: approval.acp_session_id,
                zen_session_id,
                turn_id: approval.turn_id,
                tool_call_id: approval.tool_call_id,
                decision_request_id: format!("{approval_request_id}:decision"),
                cleanup_request_id: format!("{approval_request_id}:cleanup"),
                approval_request_id,
            },
            deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(5 * 60),
            resume_state: TurnState::Streaming,
            lifecycle: PermissionLifecycle::Registered,
            selected: None,
        })
        .await
        .map_err(|error| {
            if error.public_code() == "acp.permission.already_pending" {
                BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.approval.already_pending",
                )
            } else {
                error
            }
        })
    }

    pub async fn register_pending_permission(
        &self,
        pending: PendingPermissionSnapshot,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let session = state
            .by_acp
            .get(&pending.identity.acp_session_id)
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
            })?;
        if session.zen_session_id != pending.identity.zen_session_id
            || pending.resume_state != TurnState::Streaming
            || pending.lifecycle != PermissionLifecycle::Registered
            || pending.selected.is_some()
        {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.identity_invalid",
            ));
        }
        let acp_session_id = pending.identity.acp_session_id.clone();
        if state.pending_permissions.contains_key(&acp_session_id) {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.already_pending",
            ));
        }
        state.pending_permissions.insert(
            acp_session_id,
            PendingPermissionEntry {
                snapshot: pending,
                cleanup_claimed: false,
            },
        );
        Ok(())
    }

    pub async fn pending_permission(
        &self,
        acp_session_id: &str,
    ) -> Option<PendingPermissionSnapshot> {
        self.state
            .read()
            .await
            .pending_permissions
            .get(acp_session_id)
            .map(|entry| entry.snapshot.clone())
    }

    pub async fn mark_permission_request_written(
        &self,
        acp_session_id: &str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let entry = pending_permission_mut(&mut state, acp_session_id)?;
        if entry.cleanup_claimed || entry.snapshot.lifecycle != PermissionLifecycle::Registered {
            return Err(permission_state_conflict());
        }
        entry.snapshot.lifecycle = PermissionLifecycle::RequestWritten;
        Ok(())
    }

    pub async fn select_permission_decision(
        &self,
        acp_session_id: &str,
        decision: PermissionDecision,
    ) -> Result<PermissionSelection, BridgeError> {
        let mut state = self.state.write().await;
        let entry = pending_permission_mut(&mut state, acp_session_id)?;
        if entry.cleanup_claimed {
            state.permission_diagnostics.conflict_count = state
                .permission_diagnostics
                .conflict_count
                .saturating_add(1);
            state.permission_diagnostics.last_reason_code =
                Some("acp.permission.response_conflict");
            return Ok(PermissionSelection::Conflict);
        }
        match entry.snapshot.selected {
            Some(selected) if selected == decision => {
                state.permission_diagnostics.late_response_count = state
                    .permission_diagnostics
                    .late_response_count
                    .saturating_add(1);
                state.permission_diagnostics.last_reason_code =
                    Some("acp.permission.late_response");
                Ok(PermissionSelection::Duplicate)
            }
            Some(_) => {
                state.permission_diagnostics.conflict_count = state
                    .permission_diagnostics
                    .conflict_count
                    .saturating_add(1);
                state.permission_diagnostics.last_reason_code =
                    Some("acp.permission.response_conflict");
                Ok(PermissionSelection::Conflict)
            }
            None if entry.snapshot.lifecycle == PermissionLifecycle::RequestWritten => {
                entry.snapshot.selected = Some(decision);
                entry.snapshot.lifecycle = PermissionLifecycle::ResponseSelected;
                Ok(PermissionSelection::Won)
            }
            None => Ok(PermissionSelection::Conflict),
        }
    }

    pub async fn mark_permission_decision_submitted(
        &self,
        acp_session_id: &str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let entry = pending_permission_mut(&mut state, acp_session_id)?;
        if entry.cleanup_claimed
            || entry.snapshot.selected.is_none()
            || entry.snapshot.lifecycle != PermissionLifecycle::ResponseSelected
        {
            return Err(permission_state_conflict());
        }
        entry.snapshot.lifecycle = PermissionLifecycle::DecisionSubmitted;
        Ok(())
    }

    pub async fn mark_permission_resolution_confirmed(
        &self,
        acp_session_id: &str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let entry = state
            .pending_permissions
            .get(acp_session_id)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.permission.not_pending",
                )
            })?;
        if entry.cleanup_claimed
            || entry.snapshot.lifecycle != PermissionLifecycle::DecisionSubmitted
        {
            return Err(permission_state_conflict());
        }
        let selected = entry.snapshot.selected;
        let resume_state = entry.snapshot.resume_state;
        let turn_state = state
            .by_acp
            .get(acp_session_id)
            .and_then(|session| session.in_flight.as_ref())
            .map(|turn| turn.state)
            .ok_or_else(permission_state_conflict)?;
        let restore_streaming = match (selected, turn_state) {
            (Some(PermissionDecision::ApproveOnce | PermissionDecision::ApproveSession), TurnState::SubmittingPermissionDecision) => {
                true
            }
            (
                Some(PermissionDecision::ApproveOnce | PermissionDecision::ApproveSession | PermissionDecision::RejectOnce),
                TurnState::CancelRequested | TurnState::Cancelling | TurnState::Cancelled,
            ) => false,
            (Some(PermissionDecision::RejectOnce), TurnState::SubmittingPermissionDecision) => {
                false
            }
            _ => return Err(permission_state_conflict()),
        };
        state
            .pending_permissions
            .get_mut(acp_session_id)
            .expect("pending permission validated under write lock")
            .snapshot
            .lifecycle = PermissionLifecycle::ResolutionConfirmed;
        if restore_streaming {
            let turn = get_session_mut(&mut state, acp_session_id)?
                .in_flight
                .as_mut()
                .ok_or_else(permission_state_conflict)?;
            turn.state = resume_state;
        }
        Ok(())
    }

    pub async fn claim_permission_cleanup(
        &self,
        acp_session_id: &str,
    ) -> Result<bool, BridgeError> {
        let mut state = self.state.write().await;
        let entry = pending_permission_mut(&mut state, acp_session_id)?;
        if entry.cleanup_claimed || entry.snapshot.selected.is_some() {
            return Ok(false);
        }
        entry.cleanup_claimed = true;
        entry.snapshot.lifecycle = PermissionLifecycle::CleanupClaimed;
        state.permission_diagnostics.cleanup_count =
            state.permission_diagnostics.cleanup_count.saturating_add(1);
        state.permission_diagnostics.last_reason_code = Some("acp.permission.cleanup_claimed");
        Ok(true)
    }

    pub async fn mark_permission_deny_confirmed(
        &self,
        acp_session_id: &str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let entry = pending_permission_mut(&mut state, acp_session_id)?;
        let cleanup_deny = entry.cleanup_claimed
            && entry.snapshot.lifecycle == PermissionLifecycle::CleanupClaimed;
        let selected_deny = entry.snapshot.selected == Some(PermissionDecision::RejectOnce)
            && entry.snapshot.lifecycle == PermissionLifecycle::DecisionSubmitted;
        if !cleanup_deny && !selected_deny {
            return Err(permission_state_conflict());
        }
        entry.snapshot.lifecycle = PermissionLifecycle::DeniedConfirmed;
        Ok(())
    }

    pub async fn clear_pending_permission(&self, acp_session_id: &str) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let lifecycle = state
            .pending_permissions
            .get(acp_session_id)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.permission.not_pending",
                )
            })?
            .snapshot
            .lifecycle;
        if !matches!(
            lifecycle,
            PermissionLifecycle::ResolutionConfirmed | PermissionLifecycle::DeniedConfirmed
        ) {
            return Err(permission_state_conflict());
        }
        if state.pending_permissions.remove(acp_session_id).is_none() {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.not_pending",
            ));
        }
        Ok(())
    }

    pub async fn claim_pending_approval_deny(
        &self,
        acp_session_id: &str,
    ) -> Result<bool, BridgeError> {
        self.claim_permission_cleanup(acp_session_id).await
    }

    pub async fn complete_pending_approval_deny(
        &self,
        acp_session_id: &str,
    ) -> Result<(), BridgeError> {
        self.mark_permission_deny_confirmed(acp_session_id)
            .await
            .map_err(|error| {
                if error.public_code() == "acp.permission.state_conflict" {
                    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.approval.not_claimed")
                } else {
                    error
                }
            })
    }

    pub async fn clear_pending_approval(&self, acp_session_id: &str) -> Result<(), BridgeError> {
        self.clear_pending_permission(acp_session_id)
            .await
            .map_err(|error| {
                if error.public_code() == "acp.permission.not_pending" {
                    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.approval.not_pending")
                } else {
                    error
                }
            })
    }

    pub async fn finish_confirmed_denial(&self, acp_session_id: &str) -> Result<bool, BridgeError> {
        let mut state = self.state.write().await;
        let completed = state
            .pending_permissions
            .get(acp_session_id)
            .map(|entry| entry.snapshot.lifecycle == PermissionLifecycle::DeniedConfirmed)
            .ok_or_else(|| {
                BridgeError::new(BridgeErrorKind::SessionConflict, "acp.approval.not_pending")
            })?;
        if !completed {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.approval.deny_unconfirmed",
            ));
        }
        {
            let session = get_session_mut(&mut state, acp_session_id)?;
            if !matches!(
                session.in_flight.as_ref(),
                Some(turn) if turn.state == TurnState::DenyingApproval
            ) {
                return Ok(false);
            }
            session.in_flight = None;
            session.health = SessionHealth::Ready;
        }
        state.pending_permissions.remove(acp_session_id);
        Ok(true)
    }

    pub async fn shutdown_snapshot(&self) -> ShutdownSnapshot {
        let state = self.state.read().await;
        ShutdownSnapshot {
            in_flight: state
                .by_acp
                .values()
                .filter(|session| session.in_flight.is_some())
                .cloned()
                .collect(),
            pending_permissions: state
                .pending_permissions
                .values()
                .map(|entry| entry.snapshot.clone())
                .collect(),
            pending_approvals: state
                .pending_permissions
                .values()
                .map(|entry| PendingApprovalShutdown {
                    acp_session_id: entry.snapshot.identity.acp_session_id.clone(),
                    approval_request_id: entry.snapshot.identity.approval_request_id.clone(),
                    turn_id: entry.snapshot.identity.turn_id.clone(),
                    tool_call_id: entry.snapshot.identity.tool_call_id.clone(),
                })
                .collect(),
        }
    }

    pub async fn quarantine_all_in_flight(&self, reason_code: &'static str) {
        let mut state = self.state.write().await;
        state.accepting = false;
        for session in state.by_acp.values_mut() {
            if let Some(turn) = session.in_flight.as_mut() {
                turn.state = TurnState::Failed;
                session.health = SessionHealth::Quarantined { reason_code };
            }
        }
    }
    pub async fn finish_turn(
        &self,
        acp_session_id: &str,
        expected: TurnState,
        terminal: TurnState,
    ) -> Result<bool, BridgeError> {
        let mut state = self.state.write().await;
        if !matches!(
            terminal,
            TurnState::Completed | TurnState::Refused | TurnState::Failed
        ) {
            return Err(BridgeError::new(
                BridgeErrorKind::Internal,
                "acp.turn.invalid_terminal",
            ));
        }
        if matches!(terminal, TurnState::Completed | TurnState::Refused)
            && state.pending_permissions.contains_key(acp_session_id)
        {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.still_pending",
            ));
        }
        let session = get_session_mut(&mut state, acp_session_id)?;
        let Some(turn) = session.in_flight.as_ref() else {
            return Ok(false);
        };
        if turn.state != expected {
            return Ok(false);
        }
        session.in_flight = None;
        session.health = match terminal {
            TurnState::Completed | TurnState::Refused => SessionHealth::Ready,
            TurnState::Failed => SessionHealth::Quarantined {
                reason_code: "acp.turn.failed",
            },
            _ => unreachable!("validated terminal above"),
        };
        Ok(true)
    }

    pub async fn quarantine_session(
        &self,
        acp_session_id: &str,
        reason_code: &'static str,
    ) -> Result<(), BridgeError> {
        let mut state = self.state.write().await;
        let session = get_session_mut(&mut state, acp_session_id)?;
        if matches!(session.health, SessionHealth::Quarantined { .. }) {
            return Ok(());
        }
        session.health = SessionHealth::Quarantined { reason_code };
        if let Some(turn) = session.in_flight.as_mut() {
            turn.state = TurnState::Failed;
        }
        Ok(())
    }
}

pub fn format_tool_projection_diagnostic(
    reason_code: &str,
    sequence: u64,
    event_kind: &str,
    projection_bytes: usize,
    truncated: bool,
) -> String {
    format!("acp tool projection failure reason_code={reason_code} sequence={sequence} event_kind={event_kind} projection_bytes={projection_bytes} truncated={truncated}")
}

fn get_session_mut<'a>(
    state: &'a mut RegistryState,
    acp_session_id: &str,
) -> Result<&'a mut AcpSessionState, BridgeError> {
    state
        .by_acp
        .get_mut(acp_session_id)
        .ok_or_else(|| BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found"))
}

fn pending_permission_mut<'a>(
    state: &'a mut RegistryState,
    acp_session_id: &str,
) -> Result<&'a mut PendingPermissionEntry, BridgeError> {
    state
        .pending_permissions
        .get_mut(acp_session_id)
        .ok_or_else(|| {
            BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.not_pending",
            )
        })
}

fn permission_state_conflict() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::SessionConflict,
        "acp.permission.state_conflict",
    )
}

fn validate_cancel_identity(
    acp_session_id: &str,
    zen_session_id: &str,
    turn: &InFlightTurn,
    identity: &CancelIdentity,
) -> Result<(), BridgeError> {
    if identity.acp_session_id != acp_session_id
        || identity.zen_session_id != zen_session_id
        || identity.turn_id != turn.turn_id
        || turn.cancel_request_id.as_deref() != Some(identity.cancel_request_id.as_str())
    {
        return Err(BridgeError::new(
            BridgeErrorKind::SessionConflict,
            "acp.cancel.identity_mismatch",
        ));
    }
    Ok(())
}

fn cancel_state_conflict() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::SessionConflict,
        "acp.cancel.state_conflict",
    )
}

fn turn_state_conflict() -> BridgeError {
    BridgeError::new(BridgeErrorKind::SessionConflict, "acp.turn.state_conflict")
}

fn is_terminal(state: TurnState) -> bool {
    matches!(
        state,
        TurnState::Completed | TurnState::Refused | TurnState::Cancelled | TurnState::Failed
    )
}
