use std::future::Future;
use std::pin::Pin;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseRequest {
    pub approval_request_id: String,
    pub decision: String,
    pub note: String,
}

pub trait ApprovalResponder: Send + Sync {
    fn respond<'a>(
        &'a self,
        request: ApprovalResponseRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

#[derive(Debug, Clone)]
pub struct ProductionApprovalResponder {
    endpoint: String,
}

impl ProductionApprovalResponder {
    pub fn new(endpoint: String) -> Self {
        Self { endpoint }
    }
}

impl ApprovalResponder for ProductionApprovalResponder {
    fn respond<'a>(
        &'a self,
        request: ApprovalResponseRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            crate::client::respond_approval(
                self.endpoint.clone(),
                request.approval_request_id,
                request.decision,
                request.note,
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
        })
    }
}

pub fn is_already_resolved_approval_error(message: &str) -> bool {
    message.contains("approval request already resolved")
}

pub async fn submit_approval_response(
    responder: &dyn ApprovalResponder,
    request: ApprovalResponseRequest,
) -> Result<(), String> {
    match responder.respond(request).await {
        Ok(()) => Ok(()),
        Err(message) if is_already_resolved_approval_error(&message) => Ok(()),
        Err(message) => Err(super::redact_dashboard_metadata(&message)),
    }
}
