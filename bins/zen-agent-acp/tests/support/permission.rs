use std::{collections::VecDeque, sync::Mutex};

use agent_client_protocol::schema::v1::{
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SelectedPermissionOutcome,
};
use async_trait::async_trait;
use zen_agent_acp::{
    error::BridgeError,
    permission::{AcpPermissionPort, PermissionResponseWaiter},
};

pub struct ScriptedPermissionPort {
    option_ids: Mutex<VecDeque<Result<&'static str, BridgeError>>>,
    requests: Mutex<Vec<RequestPermissionRequest>>,
}

#[allow(dead_code)]
impl ScriptedPermissionPort {
    pub fn new(option_ids: impl IntoIterator<Item = Result<&'static str, BridgeError>>) -> Self {
        Self {
            option_ids: Mutex::new(option_ids.into_iter().collect()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn approve_once() -> Self {
        Self::new([Ok("allow_once")])
    }

    pub fn reject_once() -> Self {
        Self::new([Ok("reject_once")])
    }

    pub fn requests(&self) -> Vec<RequestPermissionRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl AcpPermissionPort for ScriptedPermissionPort {
    async fn send_permission_request(
        &self,
        request: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError> {
        self.requests.lock().unwrap().push(request);
        let option_id = self
            .option_ids
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted permission response")?;
        Ok(PermissionResponseWaiter::ready(Ok(
            RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
                SelectedPermissionOutcome::new(option_id),
            )),
        )))
    }
}
