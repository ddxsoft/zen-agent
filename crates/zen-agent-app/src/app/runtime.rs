use zen_agent_domain::LlmCompactionPolicy;
use zen_agent_ports::ChatModelPort;

use crate::{
    app::composition::{RuntimeArchitecture, TaskGraphRuntimeStore},
    autonomy::service::AutonomyAppService,
    channel::service::ChannelAppService,
    extensions::service::ExtensionsAppService,
    learning::service::LearningAppService,
    mcp::authorization::McpAuthorizationAppService,
    memory::service::MemoryAppService,
    session::service::{SessionAppService, SessionEventWatchRunner},
    stewardship::service::StewardshipAppService,
    task::service::{BackgroundSchedulerRunner, TaskAppService, TaskEventWatchRunner},
};

#[derive(Clone, Debug)]
pub struct ZenAgentApp {
    architecture: RuntimeArchitecture,
}

impl ZenAgentApp {
    pub(crate) fn from_architecture(architecture: RuntimeArchitecture) -> Self {
        Self { architecture }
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

    pub fn session_event_watch_runner(&self) -> SessionEventWatchRunner {
        self.architecture().session_event_watch_runner()
    }

    pub fn task_event_watch_runner(&self) -> TaskEventWatchRunner {
        self.architecture().task_event_watch_runner()
    }

    pub fn background_scheduler_runner(&self) -> BackgroundSchedulerRunner {
        self.architecture().background_scheduler_runner()
    }

    pub fn task(&self) -> TaskAppService<'_, dyn TaskGraphRuntimeStore + '_> {
        TaskAppService::new(
            self.architecture(),
            self.architecture().task_graph_store(),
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

    pub fn mcp_authorization(&self) -> McpAuthorizationAppService<'_> {
        McpAuthorizationAppService::new(self.architecture())
    }

    pub fn diagnostics(&self) -> DiagnosticsAppService<'_> {
        DiagnosticsAppService {
            runtime: self.architecture(),
        }
    }

    pub fn runtime_options_for_test(&self) -> crate::RuntimeOptionsSnapshot {
        self.architecture().options().snapshot()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.architecture().service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> crate::RuntimeArchitectureSnapshot {
        self.architecture().snapshot()
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.architecture_mut()
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub async fn upsert_context_guard_state_for_test(
        &self,
        state: zen_agent_domain::ContextGuardState,
    ) -> anyhow::Result<zen_agent_domain::ContextGuardState> {
        self.architecture()
            .context_guard_store()
            .upsert_context_guard_state(state)
            .await
    }

    pub async fn get_context_guard_state_for_test(
        &self,
        session_id: zen_agent_domain::SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::ContextGuardState>> {
        self.architecture()
            .context_guard_store()
            .get_context_guard_state(&session_id)
            .await
    }

    pub async fn upsert_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::ContextReductionPolicyOverride,
    ) -> anyhow::Result<()> {
        self.architecture()
            .workspace_reduction_policy_store()
            .upsert_workspace_reduction_policy_override(
                workspace_id,
                override_policy,
                "test".to_owned(),
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        Ok(())
    }

    pub async fn get_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceReductionPolicyOverrideRecord>> {
        self.architecture()
            .workspace_reduction_policy_store()
            .get_workspace_reduction_policy_override(workspace_id)
            .await
    }

    pub async fn append_reduction_metric_sample_for_test(
        &self,
        sample: zen_agent_domain::ReductionInvocationMetricSample,
    ) -> anyhow::Result<()> {
        self.architecture()
            .reduction_metrics_store()
            .append_reduction_invocation_metric_sample(sample)
            .await
    }

    pub async fn get_workspace_reduction_metrics_rollup_for_test(
        &self,
        key: zen_agent_domain::ReductionMetricsComparabilityKey,
        window: zen_agent_domain::ReductionMetricsWindow,
    ) -> anyhow::Result<zen_agent_domain::ReductionMetricsRollup> {
        self.architecture()
            .reduction_metrics_store()
            .get_reduction_metrics_rollup(key, window)
            .await
    }

    pub async fn get_readiness(
        &self,
        request: crate::ReadinessRequest,
    ) -> anyhow::Result<crate::ReadinessSnapshot> {
        self.architecture().get_readiness(request).await
    }

    pub async fn read_mcp_resource_for_test(
        &self,
        request: crate::ReadMcpResourceRequest,
    ) -> anyhow::Result<crate::McpResourceReadSnapshot> {
        self.architecture()
            .read_mcp_resource_for_test(request)
            .await
    }

    pub async fn list_registered_tools(
        &self,
        query: zen_agent_ports::ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture().list_registered_tools(query).await
    }

    pub async fn list_visible_tools_for_model(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture().list_visible_tools_for_model().await
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.architecture().list_tool_registry_conflicts().await
    }

    pub async fn list_tool_output_projections_for_test(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        let events = self
            .session()
            .list_runtime_events_after(session_id, 0)
            .await?;
        let mut projections = Vec::new();
        for event in events {
            if event.event_kind != "ToolCallCompleted" {
                continue;
            }
            let payload: zen_agent_domain::ToolCallCompletedPayload =
                serde_json::from_str(&event.payload_json)?;
            if let Some(projection) = self
                .architecture()
                .get_tool_output_projection(&payload.tool_call_id)
                .await?
            {
                projections.push(projection);
            }
        }
        Ok(projections)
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

    pub async fn inspect_workspace_reduction_metrics(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.runtime
            .reduction_metrics_store()
            .list_reduction_metrics_rollups_for_workspace(
                workspace_id,
                zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs,
                    end_unix_secs,
                },
            )
            .await
    }

    pub async fn inspect_workspace_reduction_metrics_for_test(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.inspect_workspace_reduction_metrics(workspace_id, start_unix_secs, end_unix_secs)
            .await
    }
}
