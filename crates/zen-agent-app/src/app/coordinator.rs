use std::sync::Arc;

use super::composition::RuntimeServices;

#[derive(Clone)]
pub(crate) struct RuntimeCoordinator {
    services: Arc<RuntimeServices>,
}

impl RuntimeCoordinator {
    pub(crate) fn new(services: Arc<RuntimeServices>) -> Self {
        Self { services }
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.services.service_names()
    }

    pub(crate) const fn business_command_count(&self) -> usize {
        0
    }
}

impl std::fmt::Debug for RuntimeCoordinator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeCoordinator")
            .field("service_names", &self.service_names())
            .finish()
    }
}
