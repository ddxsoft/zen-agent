use std::sync::Arc;

use zen_agent_ports::AutonomyStorePort;

#[derive(Clone)]
pub(crate) struct AutonomyServiceDeps {
    pub autonomy: Arc<dyn AutonomyStorePort>,
}

#[derive(Clone)]
pub(crate) struct AutonomyService {
    deps: AutonomyServiceDeps,
}

impl AutonomyService {
    pub(crate) fn new(deps: AutonomyServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "autonomy"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = &self.deps.autonomy;
        1
    }
}
