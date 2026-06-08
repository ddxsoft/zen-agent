use std::sync::Arc;

use anyhow::Result;

use super::composition::RuntimeServices;
use crate::session::{
    api::{InterruptSessionResult, ResumeSessionResult},
    snapshot::{RuntimeEventDeltaSnapshot, SessionRuntimeSnapshot, SessionTranscriptSnapshot},
};

#[derive(Clone)]
pub(crate) struct RuntimeCoordinator {
    services: Arc<RuntimeServices>,
}

impl RuntimeCoordinator {
    pub(crate) fn new(services: Arc<RuntimeServices>) -> Self {
        Self { services }
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.services.service_names()
    }

    pub(crate) const fn business_command_count(&self) -> usize {
        6
    }

    pub(crate) async fn start_session(&self) -> Result<SessionRuntimeSnapshot> {
        self.services.session.start_session().await
    }

    pub(crate) async fn interrupt_session(
        &self,
        session_id: String,
    ) -> Result<InterruptSessionResult> {
        self.services.session.interrupt_session(session_id).await
    }

    pub(crate) async fn resume_session(&self, session_id: String) -> Result<ResumeSessionResult> {
        self.services.session.resume_session(session_id).await
    }

    pub(crate) async fn get_session_transcript(
        &self,
        session_id: String,
    ) -> Result<SessionTranscriptSnapshot> {
        self.services
            .session
            .get_session_transcript(session_id)
            .await
    }

    pub(crate) async fn list_runtime_events_after(
        &self,
        session_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.services
            .session
            .list_runtime_events_after(session_id, after_sequence_no)
            .await
    }

    pub(crate) async fn list_runtime_events_after_bounded(
        &self,
        session_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> Result<Vec<RuntimeEventDeltaSnapshot>> {
        self.services
            .session
            .list_runtime_events_after_bounded(session_id, after_sequence_no, limit)
            .await
    }
}

impl std::fmt::Debug for RuntimeCoordinator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeCoordinator")
            .field("service_names", &self.service_names())
            .finish()
    }
}
