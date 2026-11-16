use super::WorkspaceService;
use anyhow::{ensure, Result};
use zen_agent_ports::SessionContainerSpec;

impl WorkspaceService {
    /// Caller holds the existing Session lock. A failed meter records unknown
    /// truth before any new execution can proceed.
    pub(super) async fn measure_session_storage(
        &self,
        spec: &SessionContainerSpec,
    ) -> Result<bool> {
        let port = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
        let bytes = port.measure_workspace(spec).await.ok();
        self.store
            .session_workspaces
            .record_session_storage(
                &spec.identity.owner_id,
                &spec.identity.session_id,
                bytes,
                self.file_limits.private_bytes,
            )
            .await
    }

    pub(super) async fn stop_failed_storage_session(
        &self,
        spec: &SessionContainerSpec,
    ) -> Result<()> {
        let port = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
        let stopped = port.stop(spec).await.is_ok();
        self.store
            .session_workspaces
            .set_session_container_state(
                &spec.identity.owner_id,
                &spec.identity.session_id,
                "Failed",
                stopped,
            )
            .await?;
        if stopped {
            // Measure once more after all descendants have stopped. Keep the
            // original failure even if the stopped measurement now succeeds.
            let _ = self.measure_session_storage(spec).await?;
        } else {
            self.store
                .session_workspaces
                .record_session_storage(
                    &spec.identity.owner_id,
                    &spec.identity.session_id,
                    None,
                    self.file_limits.private_bytes,
                )
                .await?;
            self.store
                .session_workspaces
                .set_session_needs_attention(&spec.identity.owner_id, &spec.identity.session_id)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn enforce_session_storage(&self, spec: &SessionContainerSpec) -> Result<()> {
        let result: Result<bool> = async {
            let admitted = self.measure_session_storage(spec).await?;
            if admitted {
                // Also recheck current project authority and persistent stop
                // markers for already-reserved, long-lived executions.
                self.store
                    .session_workspaces
                    .reserve_session_container(&spec.identity.owner_id, &spec.identity.session_id)
                    .await?;
            }
            Ok(admitted)
        }.await;
        if !matches!(&result, Ok(true)) {
            self.stop_failed_storage_session(spec).await?;
        }
        ensure!(result?, "workspace.storage_not_admitted");
        Ok(())
    }

    pub(super) async fn finish_session_operation<T: Send>(
        &self,
        spec: &SessionContainerSpec,
        result: Result<T>,
    ) -> Result<T> {
        match result {
            Ok(value) => {
                self.enforce_session_storage(spec).await?;
                Ok(value)
            }
            Err(error) => {
                self.stop_failed_storage_session(spec).await?;
                Err(error)
            }
        }
    }
}
