//! The existing maintenance loop drains durable revocations; no new scheduler.
use super::WorkspaceService;
use crate::ZenAgentApp;
use anyhow::{ensure, Result};
use zen_agent_ports::TeamStopRequest;

impl WorkspaceService {
    pub async fn reconcile_team_token_usage(&self) -> Result<usize> {
        self.store.tokens.reconcile_team_token_usage(100).await
    }
    pub async fn reconcile_team_governance(&self, app: &ZenAgentApp) -> Result<usize> {
        let pending = self.store.identities.pending_team_stops(100).await?;
        let mut stopped = 0;
        for request in pending {
            let input = app
                .architecture()
                .turn_cancellations
                .governance_cancel_input(&request.session_id.0.to_string());
            let cancel = async {
                if let Some(input) = input {
                    app.session().cancel_turn(input).await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            // Cancellation must signal before waiting for the Session lock;
            // stopping exact Git jobs also releases direct HTTP operations.
            let stop = self.stop_governance_session(&request);
            let result = tokio::time::timeout(std::time::Duration::from_secs(35), async {
                let (cancelled, physical) = tokio::join!(cancel, stop);
                cancelled?;
                physical
            })
            .await;
            let proven = matches!(result, Ok(Ok(())));
            if !proven
                && self
                    .store
                    .session_workspaces
                    .session_workspace(&request.owner_id, &request.session_id)
                    .await?
                    .is_some()
            {
                self.store
                    .session_workspaces
                    .set_session_needs_attention(&request.owner_id, &request.session_id)
                    .await?;
                self.store
                    .session_workspaces
                    .record_session_storage(
                        &request.owner_id,
                        &request.session_id,
                        None,
                        self.file_limits.private_bytes,
                    )
                    .await?;
            }
            if self
                .store
                .identities
                .finish_team_stop(&request, proven)
                .await
                .is_err()
            {
                tracing::warn!(reason_code = "team.governance.stop_record_failed");
                continue;
            }
            stopped += usize::from(proven);
        }
        Ok(stopped)
    }

    async fn stop_governance_session(&self, request: &TeamStopRequest) -> Result<()> {
        // These identities came from the persistent queue, never from a client.
        let record = self
            .store
            .sessions
            .get_session(&request.session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.governance.not_found"))?;
        ensure!(
            record.owner_id == request.owner_id,
            "team.governance.owner_mismatch"
        );
        let jobs = self
            .store
            .repositories
            .repository_jobs_for_session(&request.owner_id, &request.session_id)
            .await?;
        if !jobs.is_empty() {
            let repos = self
                .repositories
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("repository.transfer_unavailable"))?;
            let transfer = repos
                .transfer
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("repository.transfer_unavailable"))?;
            for job in jobs {
                transfer
                    .cleanup_job(&job, &self.data_root.join("repository-jobs"))
                    .await?;
                if let Some(candidate) = repos
                    .store
                    .repository_candidate(&request.owner_id, &job)
                    .await?
                {
                    repos
                        .store
                        .settle_repository_candidate(
                            &request.owner_id,
                            &job,
                            "NeedsAttention",
                            true,
                            candidate.reserved_bytes,
                        )
                        .await?;
                } else {
                    repos
                        .store
                        .fail_repository_preparation(
                            &request.owner_id,
                            &request.session_id,
                            true,
                            true,
                        )
                        .await?;
                }
            }
        }
        let lock = super::session::session_lock(&self.data_root, &request.session_id)?;
        let _guard = lock.lock().await;
        let Some(state) = self
            .store
            .session_workspaces
            .session_workspace(&request.owner_id, &request.session_id)
            .await?
        else {
            return Ok(());
        };
        if state.state == "Cleaned" {
            return Ok(());
        }
        let spec = self.container_spec(&record)?;
        let port = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_unavailable"))?;
        if let Err(error) = port.stop(&spec).await {
            self.store
                .session_workspaces
                .record_session_storage(
                    &request.owner_id,
                    &request.session_id,
                    None,
                    self.file_limits.private_bytes,
                )
                .await?;
            self.store
                .session_workspaces
                .set_session_needs_attention(&request.owner_id, &request.session_id)
                .await?;
            return Err(error);
        }
        self.store
            .session_workspaces
            .set_session_container_state(&request.owner_id, &request.session_id, "Failed", true)
            .await?;
        let _ = self.measure_session_storage(&spec).await?;
        Ok(())
    }
}
