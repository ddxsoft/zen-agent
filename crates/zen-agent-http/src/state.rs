use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use zen_agent_app::mobile_access::service::MobileAccessService;
#[derive(Clone)]
pub struct HttpState {
    pub(crate) access: Arc<MobileAccessService>,
    ready: Arc<AtomicBool>,
}
impl HttpState {
    pub fn new(access: Arc<MobileAccessService>) -> Self {
        Self {
            access,
            ready: Arc::new(AtomicBool::new(true)),
        }
    }
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::SeqCst);
    }
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
}
