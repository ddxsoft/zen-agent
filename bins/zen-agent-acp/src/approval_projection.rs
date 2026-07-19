use tokio::time::Instant;

use crate::error::{BridgeError, BridgeErrorKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCorrelation {
    pub approval_request_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeniedTerminalDecision {
    EmitDenied { tool_call_id: String },
    AlreadyAcked,
}

pub struct ApprovalTerminalCoordinator {
    correlation: ApprovalCorrelation,
    deny_confirmed: bool,
    terminal_acked: bool,
    confirm_deadline: Instant,
}

impl ApprovalTerminalCoordinator {
    pub fn new_confirmed(correlation: ApprovalCorrelation, confirm_deadline: Instant) -> Self {
        Self {
            correlation,
            deny_confirmed: true,
            terminal_acked: false,
            confirm_deadline,
        }
    }

    pub fn correlation(&self) -> &ApprovalCorrelation {
        &self.correlation
    }

    pub const fn confirm_deadline(&self) -> Instant {
        self.confirm_deadline
    }

    pub fn observe_resolved(
        &self,
        approval_request_id: &str,
        turn_id: &str,
        tool_call_id: &str,
    ) -> Result<DeniedTerminalDecision, BridgeError> {
        self.validate(approval_request_id, turn_id, tool_call_id)?;
        Ok(self.decision())
    }

    pub fn observe_completion_acked(
        &mut self,
        turn_id: &str,
        tool_call_id: &str,
        denied: bool,
    ) -> Result<(), BridgeError> {
        if !self.deny_confirmed
            || !denied
            || self.correlation.turn_id != turn_id
            || self.correlation.tool_call_id != tool_call_id
        {
            return Err(deny_unconfirmed());
        }
        self.terminal_acked = true;
        Ok(())
    }

    pub fn on_deadline(&self) -> DeniedTerminalDecision {
        self.decision()
    }

    pub fn mark_synthetic_terminal_acked(&mut self, tool_call_id: &str) -> Result<(), BridgeError> {
        if self.correlation.tool_call_id != tool_call_id {
            return Err(deny_unconfirmed());
        }
        self.terminal_acked = true;
        Ok(())
    }

    pub const fn ready_to_refuse(&self) -> bool {
        self.deny_confirmed && self.terminal_acked
    }

    fn decision(&self) -> DeniedTerminalDecision {
        if self.terminal_acked {
            DeniedTerminalDecision::AlreadyAcked
        } else {
            DeniedTerminalDecision::EmitDenied {
                tool_call_id: self.correlation.tool_call_id.clone(),
            }
        }
    }

    fn validate(
        &self,
        approval_request_id: &str,
        turn_id: &str,
        tool_call_id: &str,
    ) -> Result<(), BridgeError> {
        if !self.deny_confirmed
            || self.correlation.approval_request_id != approval_request_id
            || self.correlation.turn_id != turn_id
            || self.correlation.tool_call_id != tool_call_id
        {
            return Err(deny_unconfirmed());
        }
        Ok(())
    }
}

fn deny_unconfirmed() -> BridgeError {
    BridgeError::new(BridgeErrorKind::Internal, "acp.approval.deny_unconfirmed")
}
