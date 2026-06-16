use std::sync::Arc;

use crate::app::contracts::DiagnosticsReader;

#[derive(Clone)]
pub(crate) struct DiagnosticsServiceDeps {
    pub reader: Arc<dyn DiagnosticsReader>,
}

#[derive(Clone)]
pub(crate) struct DiagnosticsService {
    deps: DiagnosticsServiceDeps,
}

impl DiagnosticsService {
    pub(crate) fn new(deps: DiagnosticsServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "diagnostics"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = &self.deps.reader;
        1
    }
}
