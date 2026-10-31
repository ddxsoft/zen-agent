use super::{
    transport::{failure, RequestBudget},
    validate_scope, validated_root, ValidatedZenKbConfig, ZenKbTransport,
};
use anyhow::Result;
use async_trait::async_trait;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendFailure, KnowledgeBackendFailureKind as Kind, KnowledgeBackendId,
    KnowledgeReasonCode, KnowledgeRequestScope,
};
use zen_agent_ports::{
    CredentialPoolPort, ExternalSourceTrustPolicyStorePort, KnowledgeBackendCheckPort,
    KnowledgeCheckLatencyBucket, KnowledgeCheckProbe, KnowledgeCheckState,
};

pub struct ZenKbKnowledgeBackendChecker {
    config: Arc<ValidatedZenKbConfig>,
    authorization_root: PathBuf,
    transport: ZenKbTransport,
}
impl ZenKbKnowledgeBackendChecker {
    pub fn new(
        config: Arc<ValidatedZenKbConfig>,
        authorization_root: PathBuf,
        credentials: Arc<dyn CredentialPoolPort>,
        trust_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Result<Self> {
        let authorization_root = validated_root(authorization_root)?;
        let transport = ZenKbTransport::new(config.clone(), credentials, trust_store)?;
        Ok(Self {
            config,
            authorization_root,
            transport,
        })
    }
    async fn probe(&self) -> Result<(KnowledgeCheckState, u32, u32)> {
        let budget = RequestBudget::new(OffsetDateTime::now_utc() + time::Duration::seconds(5))?;
        let caps = self.transport.capabilities_in(budget).await?;
        if [
            "search",
            "citations",
            "collections",
            "client_authentication",
        ]
        .iter()
        .any(|key| !caps.features[*key].implemented)
            || !caps.features["citations"].ready
            || !caps.features["collections"].ready
            || !caps.features["client_authentication"].ready
        {
            return Err(failure(Kind::IncompatibleContract));
        }
        let ready = caps.features["search"].ready && caps.readiness["retrieval"].ready;
        if !ready && (!self.config.allow_degraded || caps.index_generation.is_none()) {
            return Err(failure(Kind::IndexNotReady));
        }
        let collections = self.transport.collections_in(budget).await?;
        if self
            .config
            .collection_ids
            .iter()
            .any(|id| !collections.contains(id))
        {
            return Err(failure(Kind::ScopeDenied));
        }
        // Visibility is a check result, not proof of subsequent per-operation read permission.
        Ok((
            if ready {
                KnowledgeCheckState::Ready
            } else {
                KnowledgeCheckState::Degraded
            },
            collections.len() as u32,
            self.config.collection_ids.len() as u32,
        ))
    }
}
#[async_trait]
impl KnowledgeBackendCheckPort for ZenKbKnowledgeBackendChecker {
    async fn check_backend(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        validate_scope(&self.config, &self.authorization_root, scope, backend_id)?;
        let started = Instant::now();
        let (state, reason_code, inspected_count, readable_count, failure_count) =
            match self.probe().await {
                Ok((state, inspected, readable)) => (
                    state,
                    if state == KnowledgeCheckState::Ready {
                        KnowledgeReasonCode::BackendCheckReady
                    } else {
                        KnowledgeReasonCode::SearchDegraded
                    },
                    inspected,
                    readable,
                    0,
                ),
                Err(error) => (
                    KnowledgeCheckState::Blocked,
                    error
                        .downcast_ref::<KnowledgeBackendFailure>()
                        .map(|e| e.reason_code())
                        .unwrap_or(KnowledgeReasonCode::BackendFailed),
                    0,
                    0,
                    1,
                ),
            };
        Ok(KnowledgeCheckProbe {
            state,
            reason_code,
            inspected_count,
            readable_count,
            failure_count,
            latency_bucket: latency_bucket(started.elapsed()),
        })
    }
}
fn latency_bucket(elapsed: Duration) -> KnowledgeCheckLatencyBucket {
    if elapsed < Duration::from_millis(10) {
        KnowledgeCheckLatencyBucket::Under10Ms
    } else if elapsed < Duration::from_millis(50) {
        KnowledgeCheckLatencyBucket::Under50Ms
    } else if elapsed < Duration::from_millis(200) {
        KnowledgeCheckLatencyBucket::Under200Ms
    } else if elapsed < Duration::from_secs(1) {
        KnowledgeCheckLatencyBucket::UnderOneSecond
    } else {
        KnowledgeCheckLatencyBucket::AtLeastOneSecond
    }
}
