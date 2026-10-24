use std::sync::Arc;
use zen_agent_app::mobile_access::service::MobileAccessService;
#[derive(Clone)]
pub struct HttpState {
    pub(crate) access: Arc<MobileAccessService>,
}
impl HttpState {
    pub fn new(access: Arc<MobileAccessService>) -> Self {
        Self { access }
    }
}
