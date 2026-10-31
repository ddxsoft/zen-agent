use std::time::Duration;

use serde::Serialize;
use zen_agent_domain::{KnowledgeBackendId, KnowledgeReasonCode, KnowledgeSearchState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum KnowledgeLatencyBucket {
    Under10Ms,
    Under50Ms,
    Under200Ms,
    UnderOneSecond,
    AtLeastOneSecond,
}

impl KnowledgeLatencyBucket {
    pub(crate) fn from_duration(duration: Duration) -> Self {
        if duration < Duration::from_millis(10) {
            Self::Under10Ms
        } else if duration < Duration::from_millis(50) {
            Self::Under50Ms
        } else if duration < Duration::from_millis(200) {
            Self::Under200Ms
        } else if duration < Duration::from_secs(1) {
            Self::UnderOneSecond
        } else {
            Self::AtLeastOneSecond
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeBackendDiagnostic {
    pub adapter_kind: zen_agent_domain::KnowledgeAdapterKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_request_id: Option<String>,
    pub backend_id: KnowledgeBackendId,
    pub state: KnowledgeSearchState,
    pub reason_code: KnowledgeReasonCode,
    pub candidate_count: usize,
    pub selected_count: usize,
    pub latency_bucket: KnowledgeLatencyBucket,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeAggregateDiagnostics {
    pub state: KnowledgeSearchState,
    pub reason_code: KnowledgeReasonCode,
    pub configured_backend_count: usize,
    pub selected_backend_count: usize,
    pub ready_backend_count: usize,
    pub zero_match_backend_count: usize,
    pub degraded_backend_count: usize,
    pub timeout_backend_count: usize,
    pub candidate_count: usize,
    pub deduplicated_count: usize,
    pub selected_hit_count: usize,
    pub citation_count: usize,
    pub latency_bucket: KnowledgeLatencyBucket,
    pub backend_diagnostics: Vec<KnowledgeBackendDiagnostic>,
    pub truncated: bool,
}

impl KnowledgeAggregateDiagnostics {
    pub(crate) fn empty(configured_backend_count: usize, elapsed: Duration) -> Self {
        Self {
            state: KnowledgeSearchState::Ready,
            reason_code: KnowledgeReasonCode::BackendNoneConfigured,
            configured_backend_count,
            selected_backend_count: 0,
            ready_backend_count: 0,
            zero_match_backend_count: 0,
            degraded_backend_count: 0,
            timeout_backend_count: 0,
            candidate_count: 0,
            deduplicated_count: 0,
            selected_hit_count: 0,
            citation_count: 0,
            latency_bucket: KnowledgeLatencyBucket::from_duration(elapsed),
            backend_diagnostics: Vec::new(),
            truncated: false,
        }
    }
}
