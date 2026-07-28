use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use async_trait::async_trait;
use time::{macros::datetime, OffsetDateTime};
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeReasonCode, KnowledgeRequestOrigin, KnowledgeRequestScope,
    WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendCheckPort, KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket,
    KnowledgeCheckProbe, KnowledgeCheckState, KnowledgeCheckStorePort,
};

#[derive(Default)]
struct FakeKnowledgeCheckBoundary {
    latest: Mutex<BTreeMap<KnowledgeBackendId, KnowledgeCheckEvidence>>,
}

#[async_trait]
impl KnowledgeBackendCheckPort for FakeKnowledgeCheckBoundary {
    async fn check_backend(
        &self,
        _scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        assert_eq!(backend_id.as_str(), "docs");
        Ok(KnowledgeCheckProbe {
            state: KnowledgeCheckState::Ready,
            reason_code: KnowledgeReasonCode::BackendCheckReady,
            inspected_count: 1,
            readable_count: 1,
            failure_count: 0,
            latency_bucket: KnowledgeCheckLatencyBucket::Under10Ms,
        })
    }
}

#[async_trait]
impl KnowledgeCheckStorePort for FakeKnowledgeCheckBoundary {
    async fn upsert_latest(
        &self,
        evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        self.latest
            .lock()
            .expect("latest evidence mutex")
            .insert(evidence.backend_id.clone(), evidence.clone());
        Ok(evidence)
    }

    async fn latest(
        &self,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        Ok(self
            .latest
            .lock()
            .expect("latest evidence mutex")
            .get(backend_id)
            .cloned())
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        Ok(self
            .latest
            .lock()
            .expect("latest evidence mutex")
            .values()
            .cloned()
            .collect())
    }
}

fn assert_send_sync<T: Send + Sync>(_: &T) {}

#[tokio::test]
async fn knowledge_check_ports_are_object_safe_and_bounded() -> Result<()> {
    let backend_id = KnowledgeBackendId::new("docs")?;
    let boundary = Arc::new(FakeKnowledgeCheckBoundary::default());
    let checker: Arc<dyn KnowledgeBackendCheckPort> = boundary.clone();
    let store: Arc<dyn KnowledgeCheckStorePort> = boundary;
    assert_send_sync(&checker);
    assert_send_sync(&store);

    let scope = KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace-a".to_owned()),
        std::env::current_dir()?,
        None,
        KnowledgeRequestOrigin::Operator,
        [backend_id.clone()],
    )?;
    let probe = checker.check_backend(&scope, &backend_id).await?;
    assert_eq!(probe.state, KnowledgeCheckState::Ready);
    assert_eq!(probe.inspected_count, 1);

    let evidence = sample_evidence(backend_id.clone(), datetime!(2026-07-28 10:00 UTC));
    store.upsert_latest(evidence.clone()).await?;
    assert_eq!(store.latest(&backend_id).await?, Some(evidence.clone()));
    assert_eq!(store.list_latest().await?, vec![evidence]);
    Ok(())
}

fn sample_evidence(
    backend_id: KnowledgeBackendId,
    checked_at: OffsetDateTime,
) -> KnowledgeCheckEvidence {
    KnowledgeCheckEvidence {
        backend_id,
        state: KnowledgeCheckState::Ready,
        reason_code: KnowledgeReasonCode::BackendCheckReady,
        inspected_count: 1,
        readable_count: 1,
        failure_count: 0,
        latency_bucket: KnowledgeCheckLatencyBucket::Under10Ms,
        checked_at,
    }
}
