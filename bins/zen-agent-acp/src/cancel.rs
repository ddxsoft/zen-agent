use std::time::Duration;

use tokio::time::timeout;
use uuid::Uuid;
use zen_agent_client::{CancelTurnOutcomeSnapshot, CancelTurnSnapshot};

use crate::error::{BridgeError, BridgeErrorKind};
use crate::session_runtime::{AcpSessionRegistry, CancelStartOutcome};
use crate::zen_client::ZenTurnPort;

const CANCEL_NAMESPACE: Uuid = Uuid::from_u128(0x7f4c3d6e_9496_4c4b_a1d2_4ba7f8ad0152);

pub const ACP_CANCEL_REASON: &str = "ACP client requested cancellation";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelIdentity {
    pub acp_session_id: String,
    pub zen_session_id: String,
    pub turn_id: String,
    pub cancel_request_id: String,
}

impl CancelIdentity {
    pub fn new(acp_session_id: &str, zen_session_id: &str, turn_id: &str) -> Self {
        Self {
            acp_session_id: acp_session_id.to_owned(),
            zen_session_id: zen_session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            cancel_request_id: stable_cancel_request_id(acp_session_id, turn_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelTurnInput {
    pub identity: CancelIdentity,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelRpcDisposition {
    AwaitTerminal,
    ObserveExistingTerminal,
}

pub fn stable_cancel_request_id(acp_session_id: &str, turn_id: &str) -> String {
    let name = format!("{}:{acp_session_id}{turn_id}", acp_session_id.len());
    Uuid::new_v5(&CANCEL_NAMESPACE, name.as_bytes()).to_string()
}

pub fn classify_cancel_reply(
    identity: &CancelIdentity,
    reply: CancelTurnSnapshot,
) -> Result<CancelRpcDisposition, BridgeError> {
    if reply.session_id != identity.zen_session_id || reply.turn_id != identity.turn_id {
        return Err(BridgeError::new(
            BridgeErrorKind::SessionConflict,
            "acp.cancel.identity_mismatch",
        ));
    }
    match reply.outcome {
        CancelTurnOutcomeSnapshot::Accepted | CancelTurnOutcomeSnapshot::AlreadyCancelling => {
            Ok(CancelRpcDisposition::AwaitTerminal)
        }
        CancelTurnOutcomeSnapshot::AlreadyTerminal => {
            Ok(CancelRpcDisposition::ObserveExistingTerminal)
        }
        CancelTurnOutcomeSnapshot::NotFound => Err(BridgeError::new(
            BridgeErrorKind::SessionNotFound,
            "acp.cancel.not_found",
        )),
    }
}

pub async fn handle_cancel_notification(
    acp_session_id: &str,
    registry: &AcpSessionRegistry,
    turns: &dyn ZenTurnPort,
    rpc_timeout: Duration,
) -> Result<(), BridgeError> {
    let identity = match registry.begin_cancel(acp_session_id).await? {
        CancelStartOutcome::Dispatch(identity) => identity,
        CancelStartOutcome::Duplicate(_) | CancelStartOutcome::NoActiveTurn => return Ok(()),
    };
    let result = async {
        let reply = timeout(
            rpc_timeout,
            turns.cancel_turn(CancelTurnInput {
                identity: identity.clone(),
                reason: ACP_CANCEL_REASON.to_owned(),
            }),
        )
        .await
        .map_err(|_| {
            BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "acp.cancel.rpc_timeout",
            )
        })??;
        let disposition = classify_cancel_reply(&identity, reply)?;
        registry
            .mark_cancel_rpc_disposition(acp_session_id, &identity, disposition)
            .await
    }
    .await;
    if let Err(error) = &result {
        let _ = registry
            .fail_cancel(acp_session_id, error.public_code())
            .await;
    }
    result
}
