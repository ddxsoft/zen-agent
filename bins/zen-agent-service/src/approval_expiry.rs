use anyhow::Result;
use std::time::Duration;
use time::OffsetDateTime;
use tokio::{sync::watch, task::JoinHandle};
use zen_agent_app::{ApprovalExpirySweepResult, ExpirePendingApprovalsInput, ZenAgentApp};

pub const APPROVAL_EXPIRY_INTERVAL: Duration = Duration::from_secs(5);
pub const APPROVAL_EXPIRY_BATCH_LIMIT: usize = 100;
pub const APPROVAL_EXPIRY_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

pub struct ApprovalExpirySupervisor {
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    interactions: JoinHandle<()>,
}

impl ApprovalExpirySupervisor {
    pub async fn start(app: ZenAgentApp) -> Result<Self> {
        Self::start_with_workspace(app, None).await
    }

    pub async fn start_with_workspace(
        app: ZenAgentApp,
        workspace: Option<std::sync::Arc<zen_agent_app::workspace::WorkspaceService>>,
    ) -> Result<Self> {
        let startup = reconcile_once(&app, OffsetDateTime::now_utc()).await?;
        log_summary("approval.expiry.startup_reconcile", startup);
        if app
            .maintain_approval_cards(OffsetDateTime::now_utc())
            .await
            .is_err()
        {
            tracing::warn!(reason_code = "approval.card.maintenance_failed");
        }
        if let Some(files) = &workspace {
            files.reconcile_team_governance(&app).await?;
            if files.reconcile_team_token_usage().await.is_err() {
                tracing::warn!(reason_code = "team.tokens.recovery_pending");
            }
            files.reconcile_session_containers().await?;
        }

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let mut interaction_stop = stop_rx.clone();
        let interaction_app = app.clone();
        let interactions = tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = interaction_stop.changed() => break,
                    _ = interval.tick() => {
                        tokio::select! {
                            _ = interaction_stop.changed() => break,
                            result = interaction_app.resume_one_turn_interaction() => {
                                if result.is_err() {
                                    tracing::warn!(reason_code = "interaction.recovery.tick_failed");
                                }
                            }
                        }
                    }
                }
            }
        });
        let task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(APPROVAL_EXPIRY_INTERVAL);
            interval.tick().await;
            loop {
                tokio::select! {
                    changed = stop_rx.changed() => {
                        if changed.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = interval.tick() => {
                        match reconcile_once(&app, OffsetDateTime::now_utc()).await {
                            Ok(summary) => log_summary("approval.expiry.tick", summary),
                            Err(_) => tracing::warn!(reason_code = "approval.expiry.tick_failed"),
                        }
                        if app.maintain_approval_cards(OffsetDateTime::now_utc()).await.is_err() {
                            tracing::warn!(reason_code = "approval.card.maintenance_failed");
                        }
                        if let Some(files)=&workspace {
                            if files.reconcile_team_token_usage().await.is_err() {
                                tracing::warn!(reason_code="team.tokens.recovery_failed");
                            }
                            if files.reconcile_team_governance(&app).await.is_err() {
                                tracing::warn!(reason_code="team.governance.stop_retry_failed");
                            }
                            if files.retry_session_container_recovery().await.is_err() {
                                tracing::warn!(reason_code="session.workspace.recovery_retry_failed");
                            }
                            if files.maintain_session_containers(OffsetDateTime::now_utc().unix_timestamp()).await.is_err() {
                                tracing::warn!(reason_code="session.workspace.maintenance_failed");
                            }
                        }
                    }
                }
            }
        });
        Ok(Self { stop_tx, task, interactions })
    }

    pub fn stop_signal(&self) -> watch::Sender<bool> {
        self.stop_tx.clone()
    }

    pub async fn shutdown(self) {
        let _ = self.stop_tx.send(true);
        let mut task = self.task;
        if tokio::time::timeout(APPROVAL_EXPIRY_SHUTDOWN_TIMEOUT, &mut task)
            .await
            .is_err()
        {
            task.abort();
            tracing::warn!(reason_code = "approval.expiry.shutdown_timeout");
        }
        let _ = self.interactions.await;
    }
}

pub async fn reconcile_once(
    app: &ZenAgentApp,
    now: OffsetDateTime,
) -> Result<ApprovalExpirySweepResult> {
    app.task()
        .reconcile_fail_closed_approvals(ExpirePendingApprovalsInput {
            now,
            limit: APPROVAL_EXPIRY_BATCH_LIMIT,
        })
        .await
}

fn log_summary(reason_code: &'static str, summary: ApprovalExpirySweepResult) {
    if summary.expired_count + summary.completed_count + summary.failed_count > 0 {
        tracing::info!(
            reason_code,
            expired_count = summary.expired_count,
            completed_count = summary.completed_count,
            failed_count = summary.failed_count,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    use zen_agent_app::{RuntimeTestBuilder, SubmitPromptInput, TrustedIngressContext};
    use zen_agent_domain::ApprovalRequestId;
    use zen_agent_ports::ApprovalRequestStorePort;

    #[tokio::test]
    async fn periodic_tick_expires_due_approval_and_shutdown_joins() -> Result<()> {
        let database_url = format!(
            "sqlite://{}/zen-agent-approval-supervisor-{}.sqlite3",
            std::env::temp_dir().to_string_lossy().replace('\\', "/"),
            Uuid::new_v4()
        );
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(&database_url)
            .build_app()
            .await?;
        let session = app.session().start_session().await?;
        let turn_id = Uuid::new_v4().to_string();
        let ack = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id.clone(),
                    turn_id: Some(turn_id),
                    prompt_text: "approval:supervised".to_owned(),
                    skill_names: Vec::new(),
                },
                TrustedIngressContext::acp_bridge(),
            )
            .await?;
        let approval_id = if let Some(approval_request_id) = ack.approval_request_id.as_deref() {
            assert_eq!(ack.task_lifecycle_state, "WAITING_APPROVAL");
            ApprovalRequestId(Uuid::parse_str(approval_request_id)?)
        } else {
            assert_eq!(ack.task_lifecycle_state, "PLANNED");
            let mut found = None;
            for _ in 0..50 {
                let events = app
                    .session()
                    .list_runtime_events_after(session.session_id.clone(), 0)
                    .await?;
                if let Some(event) = events
                    .iter()
                    .find(|event| event.event_kind == "ApprovalRequired")
                {
                    let payload: zen_agent_domain::ApprovalRequiredPayload =
                        serde_json::from_str(&event.payload_json)?;
                    found = Some(ApprovalRequestId(Uuid::parse_str(
                        &payload.approval_request_id,
                    )?));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            found.expect("ApprovalRequired after early-ack")
        };
        let supervisor = ApprovalExpirySupervisor::start(app.clone()).await?;

        let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&database_url).await?;
        let mut approval = store
            .get_approval_request(&approval_id)
            .await?
            .expect("approval");
        approval.expires_at = Some(OffsetDateTime::now_utc() - time::Duration::seconds(1));
        store.update_approval_request(approval).await?;

        tokio::time::sleep(APPROVAL_EXPIRY_INTERVAL + Duration::from_millis(100)).await;
        let approval = app
            .task()
            .get_approval_request(approval_id.0.to_string())
            .await?
            .expect("approval");
        assert_eq!(approval.approval_state, "DENIED");
        supervisor.shutdown().await;
        Ok(())
    }
}
