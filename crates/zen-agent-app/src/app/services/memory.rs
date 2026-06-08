use std::sync::Arc;

use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort};

#[derive(Clone)]
pub(crate) struct MemoryServiceDeps {
    pub memories: Arc<dyn MemoryStorePort>,
    pub evidence: Arc<dyn MemoryEvidenceStorePort>,
}

#[derive(Clone)]
pub(crate) struct MemoryService {
    deps: MemoryServiceDeps,
}

impl MemoryService {
    pub(crate) fn new(deps: MemoryServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "memory"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (&self.deps.memories, &self.deps.evidence);
        2
    }
}
