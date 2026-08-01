use std::{future::Future, sync::Arc, time::Duration};

use anyhow::{ensure, Result};
use serde::Serialize;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{RuntimeEventId, RuntimeEventKind, RuntimeEventRecord};
use zen_agent_ports::{
    CleanupSessionSkillProposalsRequest, RuntimeEventStorePort, SessionSkillOperationsStorePort,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillMaintenancePolicy {
    pub enabled: bool,
    pub interval: Duration,
    pub terminal_retention: Duration,
    pub batch_limit: u32,
}

impl Default for SessionSkillMaintenancePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            interval: Duration::from_secs(60),
            terminal_retention: Duration::from_secs(604_800),
            batch_limit: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillMaintenanceSnapshot {
    pub expired_count: u32,
    pub deleted_terminal_count: u32,
    pub skipped_referenced_count: u32,
    pub has_more: bool,
    pub generated_at_unix_secs: i64,
}

#[derive(Clone)]
pub struct SessionSkillMaintenanceRunner {
    operations_store: Arc<dyn SessionSkillOperationsStorePort>,
    runtime_events: Arc<dyn RuntimeEventStorePort>,
    policy: SessionSkillMaintenancePolicy,
}

impl SessionSkillMaintenanceRunner {
    pub fn new(
        operations_store: Arc<dyn SessionSkillOperationsStorePort>,
        runtime_events: Arc<dyn RuntimeEventStorePort>,
        policy: SessionSkillMaintenancePolicy,
    ) -> Result<Self> {
        ensure!(
            !policy.interval.is_zero(),
            "cleanup interval must be positive"
        );
        ensure!(
            !policy.terminal_retention.is_zero(),
            "cleanup retention must be positive"
        );
        ensure!(
            (1..=100).contains(&policy.batch_limit),
            "cleanup batch limit is out of bounds"
        );
        Ok(Self {
            operations_store,
            runtime_events,
            policy,
        })
    }

    pub fn policy(&self) -> &SessionSkillMaintenancePolicy {
        &self.policy
    }

    pub async fn run_once(&self) -> Result<SessionSkillMaintenanceSnapshot> {
        let now = OffsetDateTime::now_utc();
        if !self.policy.enabled {
            return Ok(empty_snapshot(now));
        }
        let retention = time::Duration::try_from(self.policy.terminal_retention)?;
        let outcome = self
            .operations_store
            .cleanup_session_skill_proposals(CleanupSessionSkillProposalsRequest::new(
                now,
                now - retention,
                self.policy.batch_limit,
            )?)
            .await?;
        for expired in &outcome.expired {
            let summary = self
                .runtime_events
                .summarize_session_events(&expired.session_id)
                .await?;
            let payload_json = serde_json::to_string(&CleanupProposalExpiredPayload {
                session_id: expired.session_id.0.to_string(),
                proposal_id: expired.proposal_id.0.to_string(),
                status: expired.status.as_str().to_owned(),
                reason_code: "skill.proposal.expired",
                occurred_at_unix_secs: now.unix_timestamp(),
            })?;
            self.runtime_events
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(Uuid::new_v4()),
                    session_id: expired.session_id.clone(),
                    sequence_no: summary.last_sequence_no.unwrap_or(0) + 1,
                    event_kind: RuntimeEventKind::SkillAttachmentProposalExpired,
                    payload_json,
                    recorded_at: now,
                })
                .await?;
        }
        Ok(SessionSkillMaintenanceSnapshot {
            expired_count: u32::try_from(outcome.expired.len())?,
            deleted_terminal_count: outcome.deleted_terminal_count,
            skipped_referenced_count: outcome.skipped_referenced_count,
            has_more: outcome.has_more,
            generated_at_unix_secs: now.unix_timestamp(),
        })
    }

    pub async fn run_until_shutdown<F>(self, shutdown: F) -> Result<()>
    where
        F: Future<Output = ()> + Send,
    {
        let mut interval = tokio::time::interval(self.policy.interval);
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = interval.tick() => {
                    if let Err(error) = self.run_once().await {
                        tracing::warn!(
                            reason_code = "skill.cleanup.tick_failed",
                            error = %error,
                            "session skill cleanup tick failed"
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct CleanupProposalExpiredPayload<'a> {
    session_id: String,
    proposal_id: String,
    status: String,
    reason_code: &'a str,
    occurred_at_unix_secs: i64,
}

fn empty_snapshot(now: OffsetDateTime) -> SessionSkillMaintenanceSnapshot {
    SessionSkillMaintenanceSnapshot {
        expired_count: 0,
        deleted_terminal_count: 0,
        skipped_referenced_count: 0,
        has_more: false,
        generated_at_unix_secs: now.unix_timestamp(),
    }
}
