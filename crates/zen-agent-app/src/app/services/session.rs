use std::sync::Arc;

use zen_agent_ports::{ContextProjectionStorePort, RuntimeEventStorePort, SessionStorePort};

#[derive(Clone)]
pub(crate) struct SessionServiceDeps {
    pub sessions: Arc<dyn SessionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
}

#[derive(Clone)]
pub(crate) struct SessionService {
    deps: SessionServiceDeps,
}

impl SessionService {
    pub(crate) fn new(deps: SessionServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "session"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.sessions,
            &self.deps.runtime_events,
            &self.deps.context_projections,
        );
        3
    }
}
