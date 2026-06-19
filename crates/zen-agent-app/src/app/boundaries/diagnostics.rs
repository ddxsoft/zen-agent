use async_trait::async_trait;
use zen_agent_domain::{RuntimeEventRecord, SessionId};

use crate::{
    app::contracts::{AggregatedDiagnosticsReader, SessionDiagnosticsReader},
    stewardship::snapshot::AggregatedDiagnosticsSnapshot,
};

use super::RuntimeArchitecture;

#[async_trait]
impl SessionDiagnosticsReader for RuntimeArchitecture {
    async fn read_session_diagnostics_base(
        &self,
        session_id: &str,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<crate::app::contracts::SessionDiagnosticsBaseInput> {
        RuntimeArchitecture::read_session_diagnostics_base(
            self,
            session_id,
            after_sequence_no,
            limit,
        )
        .await
    }

    async fn inspect_session_diagnostics(
        &self,
        session_id: &str,
    ) -> anyhow::Result<crate::session::snapshot::SessionDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_session_diagnostics(self, session_id).await
    }

    async fn read_session_runtime_events(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>> {
        self.session_service()
            .read_session_runtime_events(session_id)
            .await
    }
}

#[async_trait]
impl AggregatedDiagnosticsReader for RuntimeArchitecture {
    async fn inspect_aggregated_diagnostics_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<AggregatedDiagnosticsSnapshot> {
        RuntimeArchitecture::inspect_aggregated_diagnostics(
            self,
            self,
            crate::stewardship::api::AggregatedDiagnosticsRequest {
                session_id: Some(session_id),
                goal_id: None,
                channel_adapter_id: None,
                limit,
            },
        )
        .await
    }
}
