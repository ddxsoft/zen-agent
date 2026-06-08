use std::sync::Arc;

use zen_agent_ports::StewardshipStorePort;

#[derive(Clone)]
pub(crate) struct StewardshipServiceDeps {
    pub stewardship: Arc<dyn StewardshipStorePort>,
}

#[derive(Clone)]
pub(crate) struct StewardshipService {
    deps: StewardshipServiceDeps,
}

impl StewardshipService {
    pub(crate) fn new(deps: StewardshipServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "stewardship"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = &self.deps.stewardship;
        1
    }
}
