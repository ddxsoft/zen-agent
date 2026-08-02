use std::sync::Arc;

use time::OffsetDateTime;
use zen_agent_ports::{
    SessionSkillMetricsQuery, SessionSkillMetricsRollup, SessionSkillOperationsStorePort,
    MAX_SESSION_SKILL_METRIC_EVENTS,
};

pub async fn inspect_session_skill_metrics(
    operations_store: &dyn SessionSkillOperationsStorePort,
    now: OffsetDateTime,
) -> anyhow::Result<SessionSkillMetricsRollup> {
    operations_store
        .load_session_skill_metrics(SessionSkillMetricsQuery {
            window_started_at: now - time::Duration::hours(24),
            generated_at: now,
            event_limit: MAX_SESSION_SKILL_METRIC_EVENTS,
        })
        .await
}

#[derive(Clone)]
pub struct SessionSkillMetricsInspector {
    operations_store: Arc<dyn SessionSkillOperationsStorePort>,
}

impl SessionSkillMetricsInspector {
    pub fn new(operations_store: Arc<dyn SessionSkillOperationsStorePort>) -> Self {
        Self { operations_store }
    }

    pub async fn inspect(&self, now: OffsetDateTime) -> anyhow::Result<SessionSkillMetricsRollup> {
        inspect_session_skill_metrics(self.operations_store.as_ref(), now).await
    }
}
