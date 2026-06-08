#[derive(Clone, Default)]
pub(crate) struct DiagnosticsServiceDeps;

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
        let _ = &self.deps;
        0
    }
}
