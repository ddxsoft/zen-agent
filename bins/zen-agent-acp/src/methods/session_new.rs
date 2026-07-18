use agent_client_protocol::schema::v1::{NewSessionRequest, NewSessionResponse, SessionId};
use uuid::Uuid;

use crate::{
    error::{BridgeError, BridgeErrorKind},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    zen_client::ZenSessionPort,
};

pub async fn handle_session_new(
    request: NewSessionRequest,
    zen: &dyn ZenSessionPort,
    registry: &AcpSessionRegistry,
) -> Result<NewSessionResponse, BridgeError> {
    if !request.cwd.is_absolute() {
        return Err(BridgeError::new(
            BridgeErrorKind::InvalidParams,
            "session.working_directory.must_be_absolute",
        ));
    }
    if !request.mcp_servers.is_empty() {
        return Err(BridgeError::new(
            BridgeErrorKind::Unsupported,
            "acp.session.mcp_servers.unsupported",
        ));
    }
    if !request.additional_directories.is_empty() {
        return Err(BridgeError::new(
            BridgeErrorKind::Unsupported,
            "acp.session.additional_directories.unsupported",
        ));
    }

    registry.ensure_accepting().await?;
    let snapshot = zen.start_session(request.cwd).await?;
    if snapshot.session_id.is_empty()
        || !snapshot.authorization_root.is_absolute()
        || !snapshot.working_directory.is_absolute()
    {
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "zen.session.invalid_response",
        ));
    }

    let acp_session_id = Uuid::new_v4().to_string();
    let state = AcpSessionState {
        acp_session_id: acp_session_id.clone(),
        zen_session_id: snapshot.session_id.clone(),
        authorization_root: snapshot.authorization_root,
        working_directory: snapshot.working_directory,
        cursor: snapshot.runtime_event_count,
        health: SessionHealth::Ready,
        in_flight: None,
    };
    if let Err(error) = registry.insert(state).await {
        registry
            .record_orphan_and_quarantine(snapshot.session_id, "acp.session.map_failed")
            .await;
        return Err(error);
    }

    Ok(NewSessionResponse::new(SessionId::new(acp_session_id)))
}
