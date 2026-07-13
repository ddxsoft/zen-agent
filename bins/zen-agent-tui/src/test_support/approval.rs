use crate::dashboard::approval::{ApprovalResponder, ApprovalResponseRequest};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct RecordingApprovalResponder {
    calls: Arc<Mutex<Vec<ApprovalResponseRequest>>>,
    result: Arc<Mutex<Result<(), String>>>,
}

impl RecordingApprovalResponder {
    pub fn succeeding() -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            result: Arc::new(Mutex::new(Ok(()))),
        }
    }

    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
            result: Arc::new(Mutex::new(Err(message.into()))),
        }
    }

    pub fn calls(&self) -> Vec<ApprovalResponseRequest> {
        self.calls
            .lock()
            .expect("approval recorder calls lock poisoned")
            .clone()
    }
}

impl ApprovalResponder for RecordingApprovalResponder {
    fn respond<'a>(
        &'a self,
        request: ApprovalResponseRequest,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        self.calls
            .lock()
            .expect("approval recorder calls lock poisoned")
            .push(request);
        let result = self
            .result
            .lock()
            .expect("approval recorder result lock poisoned")
            .clone();
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::approval::submit_approval_response;

    #[tokio::test]
    async fn recording_responder_captures_structured_request() {
        let recorder = RecordingApprovalResponder::succeeding();
        let request = ApprovalResponseRequest {
            approval_request_id: "approval-contract".to_owned(),
            decision: "approve".to_owned(),
            note: "contract test".to_owned(),
        };

        submit_approval_response(&recorder, request.clone())
            .await
            .expect("recording responder should succeed");

        assert_eq!(recorder.calls(), vec![request]);
    }
}
