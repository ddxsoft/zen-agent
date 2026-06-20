use zen_agent_ports::{ChatModelPort, TaskStorePort};

use crate::{
    app::composition::RuntimeArchitecture,
    app::runtime_compat::CompatFacadeHolder,
    autonomy::service::AutonomyAppService, channel::service::ChannelAppService,
    extensions::service::ExtensionsAppService, learning::service::LearningAppService,
    memory::service::MemoryAppService, session::service::SessionAppService,
    session_runtime::SessionRuntimeAppService, stewardship::service::StewardshipAppService,
    task::service::TaskAppService,
};

#[derive(Clone, Debug)]
pub struct ZenAgentApp {
    architecture: RuntimeArchitecture,
    compat: Option<CompatFacadeHolder>,
}

impl ZenAgentApp {
    pub(crate) fn from_architecture(architecture: RuntimeArchitecture) -> Self {
        Self {
            architecture,
            compat: None,
        }
    }

    pub(crate) fn from_architecture_and_compat(
        architecture: RuntimeArchitecture,
        compat: CompatFacadeHolder,
    ) -> Self {
        Self {
            architecture,
            compat: Some(compat),
        }
    }

    pub fn from_session_runtime<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >(
        facade: SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self
    where
        S: Clone + Send + Sync + 'static,
        E: Clone + Send + Sync + 'static,
        T: Clone + Send + Sync + 'static,
        TE: Clone + Send + Sync + 'static,
        TC: Clone + Send + Sync + 'static,
        AR: Clone + Send + Sync + 'static,
        BJ: Send + Sync + 'static,
        N: Send + Sync + 'static,
        P: Clone + Send + Sync + 'static,
        R: Clone + Send + Sync + 'static,
        X: Clone + Send + Sync + 'static,
        M: Clone + Send + Sync + 'static,
        Y: Clone + Send + Sync + 'static,
        Z: Clone + Send + Sync + 'static,
        Q: Clone + Send + Sync + 'static,
        K: Clone + Send + Sync + 'static,
        H: Clone + Send + Sync + 'static,
        I: Clone + Send + Sync + 'static,
        J: Clone + Send + Sync + 'static,
        L: Clone + Send + Sync + 'static,
        G: Clone + Send + Sync + 'static,
        U: Clone + Send + Sync + 'static,
    {
        let architecture = facade.runtime_architecture_ref().clone();
        Self::from_architecture_and_compat(architecture, CompatFacadeHolder::from_facade(facade))
    }

    /// M1 transitional accessor for legacy facade call sites (removed in M2).
    #[doc(hidden)]
    pub fn session_runtime_compat<R>(&self) -> &R
    where
        R: 'static,
    {
        self.compat
            .as_ref()
            .expect("ZenAgentApp has no compatibility facade")
            .downcast_ref::<R>()
            .expect("ZenAgentApp compat facade downcast failed")
    }

    pub fn runtime(&self) -> &crate::SqliteSessionRuntimeAppService {
        self.session_runtime_compat()
    }

    pub(crate) fn architecture(&self) -> &RuntimeArchitecture {
        &self.architecture
    }

    pub(crate) fn architecture_mut(&mut self) -> &mut RuntimeArchitecture {
        &mut self.architecture
    }

    pub fn session(&self) -> SessionAppService<'_, dyn ChatModelPort + '_> {
        SessionAppService::new(
            self.architecture(),
            self.architecture(),
            self.architecture.skill_attachment_policy_source(),
            self.architecture.chat_model(),
        )
    }

    pub fn task(&self) -> TaskAppService<'_, dyn TaskStorePort + '_> {
        TaskAppService::new(
            self.architecture(),
            self.architecture().task_store(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn memory(&self) -> MemoryAppService<'_> {
        MemoryAppService::new(self.architecture().memory_service())
    }

    pub fn learning(&self) -> LearningAppService<'_> {
        LearningAppService::new(self.architecture().learning_service())
    }

    pub fn channel(&self) -> ChannelAppService<'_> {
        ChannelAppService::new(self.architecture(), self.architecture())
    }

    pub fn stewardship(&self) -> StewardshipAppService<'_> {
        StewardshipAppService::new(
            self.architecture(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn autonomy(&self) -> AutonomyAppService<'_> {
        AutonomyAppService::new(self.architecture().autonomy_service())
    }

    pub fn extensions(&self) -> ExtensionsAppService<'_> {
        ExtensionsAppService::new(self.architecture())
    }

    pub fn diagnostics(&self) -> DiagnosticsAppService<'_> {
        DiagnosticsAppService {
            runtime: self.architecture(),
        }
    }

    pub async fn get_readiness(
        &self,
        request: crate::ReadinessRequest,
    ) -> anyhow::Result<crate::ReadinessSnapshot> {
        self.architecture().get_readiness(request).await
    }
}

pub struct DiagnosticsAppService<'a> {
    runtime: &'a RuntimeArchitecture,
}

impl DiagnosticsAppService<'_> {
    pub async fn inspect_tool_diagnostics(
        &self,
    ) -> anyhow::Result<crate::task::snapshot::ToolDiagnosticsSnapshot> {
        self.runtime.inspect_tool_diagnostics().await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<zen_agent_domain::McpServerCheckEvidence> {
        self.runtime.check_mcp_server_for_operator(server_id).await
    }

    pub async fn inspect_aggregated_diagnostics(
        &self,
        request: crate::AggregatedDiagnosticsRequest,
    ) -> anyhow::Result<crate::AggregatedDiagnosticsSnapshot> {
        self.runtime
            .inspect_aggregated_diagnostics(self.runtime, request)
            .await
    }
}
