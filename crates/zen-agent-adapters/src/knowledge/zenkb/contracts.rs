//! Public REST wire types. Response extensions are ignored; required fields stay required.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
use zen_agent_domain::{KnowledgeBackendFailure, KnowledgeBackendFailureKind};
type Validation = Result<(), KnowledgeBackendFailure>;
fn invalid() -> KnowledgeBackendFailure {
    KnowledgeBackendFailure::new(KnowledgeBackendFailureKind::InvalidResponse)
}
fn require(condition: bool) -> Validation {
    if condition {
        Ok(())
    } else {
        Err(invalid())
    }
}
fn hash_valid(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn service_name() -> String {
    "ZenKB".to_owned()
}
fn one() -> u8 {
    1
}
pub fn validate_contract_version(version: &str) -> Validation {
    let valid = version.split_once('.').is_some_and(|(major, minor)| {
        matches!(major, "2" | "3")
            && !minor.is_empty()
            && minor.len() <= 10
            && minor.bytes().all(|c| c.is_ascii_digit())
    });
    if valid {
        Ok(())
    } else {
        Err(KnowledgeBackendFailure::new(
            KnowledgeBackendFailureKind::IncompatibleContract,
        ))
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenKbCapabilityState {
    pub implemented: bool,
    pub ready: bool,
    pub reason: Option<String>,
}
impl ZenKbCapabilityState {
    pub fn validate(&self) -> Validation {
        require(!self.ready || self.implemented)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenKbCapabilities {
    pub request_id: String,
    #[serde(default = "service_name")]
    pub service_name: String,
    pub service_version: String,
    pub contract_version: String,
    pub instance_id: Uuid,
    pub features: BTreeMap<String, ZenKbCapabilityState>,
    pub limits: BTreeMap<String, u64>,
    pub index_generation: Option<Uuid>,
    pub embedding_profile_id: Option<Uuid>,
    pub readiness: BTreeMap<String, ZenKbCapabilityState>,
    #[serde(default)]
    pub diagnostics: BTreeMap<String, ZenKbCapabilityState>,
}
impl ZenKbCapabilities {
    pub fn validate(&self) -> Validation {
        validate_contract_version(&self.contract_version)?;
        require(self.service_name == "ZenKB" && !self.service_version.is_empty())?;
        for name in [
            "search",
            "citations",
            "collections",
            "client_authentication",
        ] {
            require(self.features.contains_key(name))?;
        }
        require(self.readiness.contains_key("retrieval"))?;
        for name in [
            "query_bytes",
            "max_top_k",
            "search_text_bytes",
            "search_response_bytes",
            "max_fetch_bytes",
            "max_deadline_ms",
        ] {
            require(self.limits.get(name).is_some_and(|n| *n > 0))?;
        }
        for state in self
            .features
            .values()
            .chain(self.readiness.values())
            .chain(self.diagnostics.values())
        {
            state.validate()?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZenKbCollectionState {
    Active,
    Archived,
    Deleted,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenKbCollection {
    pub request_id: String,
    pub id: Uuid,
    pub title: String,
    pub state: ZenKbCollectionState,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenKbCollectionPage {
    pub request_id: String,
    pub items: Vec<ZenKbCollection>,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZenKbLocator {
    pub start_char: u64,
    pub end_char: u64,
    pub start_line: u64,
    pub end_line: u64,
    pub page_start: Option<u64>,
    pub page_end: Option<u64>,
    #[serde(default)]
    pub generated_description: bool,
}
impl ZenKbLocator {
    pub fn validate(&self) -> Validation {
        require(
            self.end_char > self.start_char
                && self.start_line >= 1
                && self.end_line >= self.start_line,
        )?;
        require(match (self.page_start, self.page_end) {
            (None, None) => true,
            (Some(a), Some(b)) => a >= 1 && b >= a,
            _ => false,
        })
    }
}
// Citation tokens intentionally have no Debug implementation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZenKbCitation {
    pub reference: String,
    pub key_id: String,
    #[serde(default = "one")]
    pub schema_version: u8,
    pub instance_id: Uuid,
    pub collection_id: Uuid,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub chunk_id: Uuid,
    pub text_hash: String,
    pub locator: ZenKbLocator,
    pub version_uri: String,
}
impl ZenKbCitation {
    pub fn validate(&self) -> Validation {
        self.locator.validate()?;
        require(
            self.schema_version == 1
                && !self.reference.is_empty()
                && self.reference.len() <= 16384
                && !self.key_id.is_empty()
                && self.key_id.len() <= 128
                && hash_valid(&self.text_hash),
        )?;
        require(
            self.version_uri
                == format!(
                    "zenkb://{}/documents/{}/revisions/{}#chunk={}",
                    self.instance_id, self.document_id, self.revision_id, self.chunk_id
                ),
        )
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZenKbSearchStatus {
    Ok,
    NoMatch,
    Degraded,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZenKbRankingMethod {
    Qwen3Reranker,
    Rrf,
    ModelRerank,
}
impl ZenKbRankingMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qwen3Reranker => "qwen3_reranker",
            Self::Rrf => "rrf",
            Self::ModelRerank => "model_rerank",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZenKbRerankerIdentity {
    pub source: String,
    pub model_name: String,
    pub protocol: String,
    pub adapter_version: String,
    pub score_kind: String,
    pub model_id: Option<Uuid>,
    pub model_revision_id: Option<Uuid>,
    pub model_revision: Option<u64>,
    pub connection_id: Option<Uuid>,
    pub connection_revision: Option<u64>,
    pub upstream_revision: Option<String>,
    pub mutable_remote: bool,
    pub native_manifest_hash: Option<String>,
}
impl ZenKbRerankerIdentity {
    fn validate(&self) -> Validation {
        require(
            matches!(self.source.as_str(), "catalog" | "legacy_qwen")
                && !self.model_name.is_empty()
                && !self.adapter_version.is_empty()
                && matches!(
                    (self.protocol.as_str(), self.score_kind.as_str()),
                    ("qwen_native", "qwen_logit_margin")
                        | ("cohere_rerank", "cohere_relevance_score")
                        | ("openai_rerank", "openai_relevance_score")
                )
                && self.model_revision != Some(0)
                && self.connection_revision != Some(0)
                && self
                    .native_manifest_hash
                    .as_ref()
                    .map_or(true, |v| hash_valid(v)),
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZenKbWarning {
    pub code: String,
    pub message: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbSearchHit {
    pub collection_id: Uuid,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub chunk_set_id: Uuid,
    pub chunk_id: Uuid,
    pub title: String,
    pub text: String,
    pub text_hash: String,
    pub locator: ZenKbLocator,
    pub citation: ZenKbCitation,
    pub rank: u32,
    pub ranking_method: ZenKbRankingMethod,
    #[serde(deserialize_with = "Option::<f64>::deserialize")]
    pub rerank_score: Option<f64>,
    pub reranker: Option<ZenKbRerankerIdentity>,
    pub semantic_score: Option<f64>,
    pub lexical_score: Option<f64>,
    pub fusion_score: Option<f64>,
    pub truncated: bool,
}
impl ZenKbSearchHit {
    pub fn validate(&self) -> Validation {
        self.locator.validate()?;
        self.citation.validate()?;
        if let Some(identity) = &self.reranker {
            identity.validate()?;
        }
        require(match self.ranking_method {
            ZenKbRankingMethod::Rrf => self.rerank_score.is_none() && self.reranker.is_none(),
            ZenKbRankingMethod::ModelRerank => {
                self.rerank_score.is_some() && self.reranker.is_some()
            }
            ZenKbRankingMethod::Qwen3Reranker => {
                self.rerank_score.is_some() && self.reranker.is_none()
            }
        })?;
        require(
            self.rank > 0
                && self.rerank_score.map_or(true, f64::is_finite)
                && hash_valid(&self.text_hash)
                && [self.semantic_score, self.lexical_score, self.fusion_score]
                    .into_iter()
                    .flatten()
                    .all(f64::is_finite),
        )?;
        require(
            self.collection_id == self.citation.collection_id
                && self.document_id == self.citation.document_id
                && self.revision_id == self.citation.revision_id
                && self.chunk_id == self.citation.chunk_id
                && self.text_hash == self.citation.text_hash
                && self.locator == self.citation.locator,
        )
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbSearchResponse {
    pub request_id: String,
    pub index_generation: Uuid,
    pub status: ZenKbSearchStatus,
    pub duration_ms: f64,
    pub warnings: Vec<ZenKbWarning>,
    pub truncated: bool,
    pub hits: Vec<ZenKbSearchHit>,
    pub ranking_method: Option<ZenKbRankingMethod>,
    pub reranker: Option<ZenKbRerankerIdentity>,
}
impl ZenKbSearchResponse {
    pub fn validate(&self) -> Validation {
        require(self.duration_ms.is_finite() && self.duration_ms >= 0.0 && self.hits.len() <= 30)?;
        require(match self.status {
            ZenKbSearchStatus::Ok => !self.hits.is_empty(),
            ZenKbSearchStatus::NoMatch => self.hits.is_empty(),
            ZenKbSearchStatus::Degraded => !self.warnings.is_empty(),
        })?;
        if let Some(method) = self.ranking_method {
            require(match method {
                ZenKbRankingMethod::Rrf => self.reranker.is_none(),
                ZenKbRankingMethod::ModelRerank => self.reranker.is_some(),
                ZenKbRankingMethod::Qwen3Reranker => false,
            })?;
            if let Some(identity) = &self.reranker {
                identity.validate()?;
            }
        } else {
            require(
                self.reranker.is_none()
                    && self
                        .hits
                        .iter()
                        .all(|h| h.ranking_method == ZenKbRankingMethod::Qwen3Reranker),
            )?;
        }
        let mut seen = BTreeSet::new();
        let mut rank = 0;
        for hit in &self.hits {
            hit.validate()?;
            if let Some(method) = self.ranking_method {
                require(hit.ranking_method == method && hit.reranker == self.reranker)?;
            }
            require(
                hit.rank > rank
                    && seen.insert((
                        hit.collection_id,
                        hit.document_id,
                        hit.revision_id,
                        hit.chunk_id,
                    )),
            )?;
            rank = hit.rank;
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbNeighbor {
    pub chunk_id: Uuid,
    pub text: String,
    pub text_hash: String,
    pub locator: ZenKbLocator,
    #[serde(default)]
    pub truncated: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbResolveResponse {
    pub request_id: String,
    pub collection_id: Uuid,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub chunk_set_id: Uuid,
    pub chunk_id: Uuid,
    pub text: String,
    pub text_hash: String,
    pub locator: ZenKbLocator,
    pub citation: ZenKbCitation,
    pub neighbors: Vec<ZenKbNeighbor>,
    pub superseded: bool,
    pub current_revision_id: Option<Uuid>,
    pub truncated: bool,
}
impl ZenKbResolveResponse {
    pub fn validate(&self) -> Validation {
        self.locator.validate()?;
        self.citation.validate()?;
        require(
            hash_valid(&self.text_hash)
                && self.collection_id == self.citation.collection_id
                && self.document_id == self.citation.document_id
                && self.revision_id == self.citation.revision_id
                && self.chunk_id == self.citation.chunk_id
                && self.text_hash == self.citation.text_hash
                && self.locator == self.citation.locator,
        )?;
        for neighbor in &self.neighbors {
            neighbor.locator.validate()?;
            require(hash_valid(&neighbor.text_hash))?;
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZenKbSearchFilters {
    pub document_ids: Option<Vec<Uuid>>,
    pub tags: Option<Vec<String>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZenKbSearchRequest {
    pub query: String,
    pub collection_ids: Vec<Uuid>,
    pub top_k: usize,
    pub text_budget_bytes: usize,
    pub deadline_ms: u64,
    pub filters: Option<ZenKbSearchFilters>,
    pub allow_degraded: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZenKbErrorCode {
    AuthenticationRequired,
    ScopeDenied,
    ResourceUnavailable,
    IndexNotReady,
    CitationMismatch,
    InvalidRequest,
    CapacityExceeded,
    ModelUnavailable,
    BackendUnavailable,
    DeadlineExceeded,
}
impl ZenKbErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthenticationRequired => "authentication_required",
            Self::ScopeDenied => "scope_denied",
            Self::ResourceUnavailable => "resource_unavailable",
            Self::IndexNotReady => "index_not_ready",
            Self::CitationMismatch => "citation_mismatch",
            Self::InvalidRequest => "invalid_request",
            Self::CapacityExceeded => "capacity_exceeded",
            Self::ModelUnavailable => "model_unavailable",
            Self::BackendUnavailable => "backend_unavailable",
            Self::DeadlineExceeded => "deadline_exceeded",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbErrorDetail {
    pub code: ZenKbErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(default)]
    pub details: BTreeMap<String, String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ZenKbErrorEnvelope {
    pub request_id: String,
    pub error: ZenKbErrorDetail,
}
