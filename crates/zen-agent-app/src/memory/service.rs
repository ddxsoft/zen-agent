use std::marker::PhantomData;

use anyhow::Result;

use crate::{
    app::services::memory::MemoryService,
    memory::snapshot::{MemoryEvidenceSnapshot, MemorySnapshot},
};

#[derive(Clone, Copy)]
pub struct MemoryAppService<
    'a,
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
> {
    service: &'a MemoryService,
    _marker: PhantomData<(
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
    )>,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    MemoryAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub(crate) fn new(service: &'a MemoryService) -> Self {
        Self {
            service,
            _marker: PhantomData,
        }
    }

    pub async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service.remember_user_memory(title, content).await
    }

    pub async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service
            .remember_workspace_memory(workspace_id, title, content)
            .await
    }

    pub async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> Result<MemorySnapshot> {
        self.service
            .remember_session_memory(session_id, source_task_id, title, content)
            .await
    }

    pub async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_session(session_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_goal(goal_id, limit)
            .await
    }

    pub async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<MemoryEvidenceSnapshot>> {
        self.service
            .list_memory_evidence_for_workspace(workspace_id, limit)
            .await
    }

    pub async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> Result<MemoryEvidenceSnapshot> {
        self.service
            .ingest_memory_evidence_for_test(session_id, goal_id, source_text)
            .await
    }

    pub async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> Result<()> {
        self.service
            .attempt_session_memory_write_for_test(session_id, task_id, title, content)
            .await
    }
}
