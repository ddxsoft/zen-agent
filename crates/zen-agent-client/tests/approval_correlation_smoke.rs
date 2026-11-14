use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::{
    respond_approval, respond_approval_correlated, respond_approval_scoped, ApprovalScopeSnapshot,
    CorrelatedApprovalResponseRequest, ScopedApprovalResponseRequest,
};
use zen_agent_proto::control::{
    approval_control_server::{ApprovalControl, ApprovalControlServer},
    ListRememberedApprovalsReply, ListRememberedApprovalsRequest, RespondApprovalReply,
    RespondApprovalRequest, RevokeRememberedApprovalReply, RevokeRememberedApprovalRequest,
};

#[derive(Clone, Default)]
struct ApprovalCaptureService {
    requests: Arc<Mutex<Vec<RespondApprovalRequest>>>,
}

#[tonic::async_trait]
impl ApprovalControl for ApprovalCaptureService {
    async fn get_approval_decision_summary(
        &self,
        _: tonic::Request<zen_agent_proto::control::GetApprovalDecisionSummaryRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetApprovalDecisionSummaryReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("not used by correlation fixture"))
    }

    async fn respond_approval(
        &self,
        request: Request<RespondApprovalRequest>,
    ) -> Result<Response<RespondApprovalReply>, Status> {
        let request = request.into_inner();
        self.requests.lock().unwrap().push(request.clone());
        let effective_scope = if request.approval_request_id == "approval-2" {
            99
        } else {
            request.approval_scope
        };
        Ok(Response::new(RespondApprovalReply {
            approval_request_id: request.approval_request_id,
            approval_state: "DENIED".to_owned(),
            task_id: "task-1".to_owned(),
            task_lifecycle_state: "CANCELED".to_owned(),
            session_id: request.session_id,
            turn_id: request.turn_id,
            tool_call_id: request.tool_call_id,
            request_id: request.request_id,
            effective_scope,
        }))
    }

    async fn list_remembered_approvals(
        &self,
        _: Request<ListRememberedApprovalsRequest>,
    ) -> Result<Response<ListRememberedApprovalsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn revoke_remembered_approval(
        &self,
        _: Request<RevokeRememberedApprovalRequest>,
    ) -> Result<Response<RevokeRememberedApprovalReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

#[tokio::test]
async fn client_approval_correlation_preserves_strict_and_legacy_contracts(
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let service = ApprovalCaptureService::default();
    let requests = service.requests.clone();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(ApprovalControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
    });

    let correlated = respond_approval_correlated(
        endpoint.clone(),
        CorrelatedApprovalResponseRequest {
            approval_request_id: "approval-1".to_owned(),
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            tool_call_id: "tool-1".to_owned(),
            request_id: "request-1".to_owned(),
            decision: "deny".to_owned(),
            note: "unsafe".to_owned(),
            remember_for_profile: false,
        },
    )
    .await?;
    let legacy = respond_approval(
        endpoint.clone(),
        "approval-2".to_owned(),
        "deny".to_owned(),
        "legacy".to_owned(),
        false,
    )
    .await?;

    let scoped = respond_approval_scoped(
        endpoint.clone(),
        ScopedApprovalResponseRequest {
            approval_request_id: "approval-3".to_owned(),
            session_id: "session-3".to_owned(),
            turn_id: "turn-3".to_owned(),
            tool_call_id: "tool-3".to_owned(),
            request_id: "request-3".to_owned(),
            decision: "approve".to_owned(),
            note: "bounded".to_owned(),
            approval_scope: ApprovalScopeSnapshot::Session,
        },
    )
    .await?;

    let captured = requests.lock().unwrap();
    assert_eq!(captured.len(), 3);
    assert_eq!(captured[0].session_id, "session-1");
    assert_eq!(captured[0].turn_id, "turn-1");
    assert_eq!(captured[0].tool_call_id, "tool-1");
    assert_eq!(captured[0].request_id, "request-1");
    assert!(captured[1].session_id.is_empty());
    assert!(captured[1].turn_id.is_empty());
    assert!(captured[1].tool_call_id.is_empty());
    assert!(captured[1].request_id.is_empty());
    assert_eq!(
        captured[2].approval_scope,
        zen_agent_proto::control::ApprovalScopeValue::Session as i32
    );

    assert_eq!(correlated.session_id, "session-1");
    assert_eq!(correlated.turn_id, "turn-1");
    assert_eq!(correlated.tool_call_id, "tool-1");
    assert_eq!(correlated.request_id, "request-1");
    assert!(legacy.session_id.is_empty());
    assert!(legacy.turn_id.is_empty());
    assert!(legacy.tool_call_id.is_empty());
    assert!(legacy.request_id.is_empty());
    assert_eq!(legacy.effective_scope, ApprovalScopeSnapshot::Unknown(99));
    assert_eq!(scoped.effective_scope, ApprovalScopeSnapshot::Session);
    drop(captured);
    server.abort();
    Ok(())
}
