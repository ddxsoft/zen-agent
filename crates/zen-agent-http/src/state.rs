use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use zen_agent_app::mobile_access::service::MobileAccessService;
#[derive(Clone)]
pub struct HttpState {
    pub(crate) access: Arc<MobileAccessService>,
    pub(crate) app: Option<zen_agent_app::ZenAgentApp>,
    pub(crate) document_downloads: Arc<tokio::sync::Semaphore>,
    ready: Arc<AtomicBool>,
}
impl HttpState {
    pub fn new(access: Arc<MobileAccessService>) -> Self {
        Self {
            access,
            app: None,
            document_downloads: Arc::new(tokio::sync::Semaphore::new(2)),
            ready: Arc::new(AtomicBool::new(true)),
        }
    }
    pub fn with_app(mut self, app: zen_agent_app::ZenAgentApp) -> Self {
        self.app = Some(app);
        self
    }
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::SeqCst);
    }
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
}
