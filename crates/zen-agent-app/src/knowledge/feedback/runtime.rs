use super::{KnowledgeFeedbackService, KnowledgeUseTracker};
use anyhow::{ensure, Result};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::{KnowledgeFeedbackStorePort, SessionStorePort};

/// Shared by production tools, local operator entries and the maintenance worker.
#[derive(Clone)]
pub struct RuntimeKnowledgeFeedbackDeps {
    pub tracker: Arc<KnowledgeUseTracker>,
    pub service: Arc<KnowledgeFeedbackService>,
    store: Arc<dyn KnowledgeFeedbackStorePort>,
}
impl RuntimeKnowledgeFeedbackDeps {
    pub fn new(store: Arc<dyn KnowledgeFeedbackStorePort>) -> Self {
        Self {
            tracker: Arc::new(KnowledgeUseTracker::new(store.clone())),
            service: Arc::new(KnowledgeFeedbackService::new(store.clone())),
            store,
        }
    }
    pub fn enabled(&self) -> bool {
        self.tracker.enabled()
    }
    pub async fn set_enabled(&self, enabled: bool) {
        if enabled {
            self.service.set_enabled(true).await;
            self.tracker.set_enabled(true).await;
        } else {
            self.stop_admission();
            self.tracker.set_enabled(false).await;
            self.service.set_enabled(false).await;
        }
    }
    pub fn stop_admission(&self) {
        self.tracker.stop_admission();
    }
    async fn session(
        &self,
        sessions: &dyn SessionStorePort,
        session_id: &str,
        ingress: &crate::TrustedIngressContext,
    ) -> Result<SessionRecord> {
        ensure!(self.enabled(), "knowledge.feedback_disabled");
        ensure!(
            ingress.allows_reusable()
                && ingress.origin() == Some(ExecutionOrigin::LocalInteractive),
            "knowledge.feedback_local_provenance_required"
        );
        let id = SessionId(
            uuid::Uuid::parse_str(session_id)
                .map_err(|_| anyhow::anyhow!("knowledge.feedback_invalid_id"))?,
        );
        ensure!(
            sessions.session_authority_restriction(&id).await?
                == SessionAuthorityRestriction::LocalCapable,
            "knowledge.feedback_scope_denied"
        );
        sessions
            .get_session(&id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_scope_denied"))
    }
    pub(crate) async fn user_feedback(
        &self,
        sessions: &dyn SessionStorePort,
        session: &str,
        input: &KnowledgeFeedbackInput,
        ingress: &crate::TrustedIngressContext,
    ) -> Result<KnowledgeFeedbackReceipt> {
        input.validate()?;
        let current = self.session(sessions, session, ingress).await?;
        let owner = self
            .store
            .retained_search_owner(&current.session_id, &input.search_id)
            .await?;
        let expected = super::tracking::owner_from_parts(
            current.owner_id,
            current.project_id,
            &current.workspace_id,
            session,
            &owner.task_id,
            &owner.turn_id,
            &current.authorization_root,
        )?;
        ensure!(owner == expected, "knowledge.feedback_scope_denied");
        // Recheck current restriction immediately before the explicit write.
        let latest = self.session(sessions, session, ingress).await?;
        let latest_owner = super::tracking::owner_from_parts(
            latest.owner_id,
            latest.project_id,
            &latest.workspace_id,
            session,
            &owner.task_id,
            &owner.turn_id,
            &latest.authorization_root,
        )?;
        ensure!(owner == latest_owner, "knowledge.feedback_scope_denied");
        self.service.user_feedback(&owner, input).await
    }
    pub(crate) async fn user_usage(
        &self,
        sessions: &dyn SessionStorePort,
        session: &str,
        days: u8,
        ingress: &crate::TrustedIngressContext,
    ) -> Result<KnowledgeUsageReport> {
        let current = self.session(sessions, session, ingress).await?;
        let owner = super::tracking::owner_from_parts(
            current.owner_id,
            current.project_id,
            &current.workspace_id,
            session,
            "operator",
            "operator",
            &current.authorization_root,
        )?;
        let report = self.service.usage(&owner, days).await?;
        let latest = self.session(sessions, session, ingress).await?;
        ensure!(
            latest.workspace_id == current.workspace_id
                && latest.authorization_root == current.authorization_root,
            "knowledge.feedback_scope_denied"
        );
        Ok(report)
    }
}

impl crate::ZenAgentApp {
    pub async fn record_user_knowledge_feedback(
        &self,
        session_id: String,
        input: KnowledgeFeedbackInput,
        ingress: crate::TrustedIngressContext,
    ) -> Result<KnowledgeFeedbackReceipt> {
        let deps = self
            .architecture()
            .options()
            .knowledge_feedback
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_disabled"))?;
        deps.user_feedback(
            self.architecture().feedback_sessions().as_ref(),
            &session_id,
            &input,
            &ingress,
        )
        .await
    }
    pub async fn knowledge_usage_for_operator(
        &self,
        session_id: String,
        days: u8,
        ingress: crate::TrustedIngressContext,
    ) -> Result<KnowledgeUsageReport> {
        let deps = self
            .architecture()
            .options()
            .knowledge_feedback
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("knowledge.feedback_disabled"))?;
        deps.user_usage(
            self.architecture().feedback_sessions().as_ref(),
            &session_id,
            days,
            &ingress,
        )
        .await
    }
}
