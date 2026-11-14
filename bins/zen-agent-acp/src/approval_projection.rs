use tokio::time::Instant;

use crate::{
    error::{BridgeError, BridgeErrorKind},
    permission::{ApprovalResolution, PermissionDecision},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCorrelation {
    pub approval_request_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionAction {
    Resume,
    EmitDenied { sequence: u64 },
    AlreadyTerminal,
}

pub struct ApprovalResolutionCoordinator {
    correlation: ApprovalCorrelation,
    decision: PermissionDecision,
    rpc_confirmed: bool,
    terminal_acked: bool,
    confirm_deadline: Instant,
}

impl ApprovalResolutionCoordinator {
    pub fn new_confirmed(
        correlation: ApprovalCorrelation,
        decision: PermissionDecision,
        confirm_deadline: Instant,
    ) -> Self {
        Self {
            correlation,
            decision,
            rpc_confirmed: true,
            terminal_acked: false,
            confirm_deadline,
        }
    }

    pub fn correlation(&self) -> &ApprovalCorrelation {
        &self.correlation
    }

    pub const fn decision(&self) -> PermissionDecision {
        self.decision
    }

    pub const fn confirm_deadline(&self) -> Instant {
        self.confirm_deadline
    }

    pub fn observe_resolved(
        &self,
        approval_request_id: &str,
        turn_id: &str,
        tool_call_id: &str,
        resolution: ApprovalResolution,
        sequence: u64,
    ) -> Result<ResolutionAction, BridgeError> {
        self.validate(approval_request_id, turn_id, tool_call_id)?;
        match (self.decision, resolution) {
            (PermissionDecision::ApproveOnce | PermissionDecision::ApproveSession, ApprovalResolution::Approved) => {
                Ok(ResolutionAction::Resume)
            }
            (PermissionDecision::RejectOnce, ApprovalResolution::Denied) if self.terminal_acked => {
                Ok(ResolutionAction::AlreadyTerminal)
            }
            (PermissionDecision::RejectOnce, ApprovalResolution::Denied) => {
                Ok(ResolutionAction::EmitDenied { sequence })
            }
            _ => Err(resolution_mismatch()),
        }
    }

    pub fn observe_completion_acked(
        &mut self,
        turn_id: &str,
        tool_call_id: &str,
        denied: bool,
    ) -> Result<(), BridgeError> {
        if !self.rpc_confirmed
            || self.decision != PermissionDecision::RejectOnce
            || !denied
            || self.correlation.turn_id != turn_id
            || self.correlation.tool_call_id != tool_call_id
        {
            return Err(resolution_mismatch());
        }
        self.terminal_acked = true;
        Ok(())
    }

    pub fn on_deadline(&self, sequence: u64) -> Result<ResolutionAction, BridgeError> {
        if self.decision != PermissionDecision::RejectOnce {
            return Err(resolution_mismatch());
        }
        Ok(if self.terminal_acked {
            ResolutionAction::AlreadyTerminal
        } else {
            ResolutionAction::EmitDenied { sequence }
        })
    }

    pub fn mark_synthetic_terminal_acked(&mut self, tool_call_id: &str) -> Result<(), BridgeError> {
        if self.decision != PermissionDecision::RejectOnce
            || self.correlation.tool_call_id != tool_call_id
        {
            return Err(resolution_mismatch());
        }
        self.terminal_acked = true;
        Ok(())
    }

    pub const fn ready_to_refuse(&self) -> bool {
        self.rpc_confirmed
            && matches!(self.decision, PermissionDecision::RejectOnce)
            && self.terminal_acked
    }

    fn validate(
        &self,
        approval_request_id: &str,
        turn_id: &str,
        tool_call_id: &str,
    ) -> Result<(), BridgeError> {
        if !self.rpc_confirmed
            || self.correlation.approval_request_id != approval_request_id
            || self.correlation.turn_id != turn_id
            || self.correlation.tool_call_id != tool_call_id
        {
            return Err(resolution_mismatch());
        }
        Ok(())
    }
}

fn resolution_mismatch() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::Internal,
        "acp.permission.resolution_mismatch",
    )
}
