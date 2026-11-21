use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    ContextCandidateId, CredentialReference, ExternalSourceTrustPolicyId, SessionId, WorkspaceId,
};

pub const MAX_KNOWLEDGE_ID_BYTES: usize = 128;
pub const MAX_KNOWLEDGE_QUERY_BYTES: usize = 4_096;
pub const MAX_KNOWLEDGE_TOP_K: usize = 50;
pub const MAX_KNOWLEDGE_TOKEN_BUDGET: usize = 32_768;
pub const MAX_KNOWLEDGE_BACKEND_FILTERS: usize = 32;
pub const MAX_KNOWLEDGE_SOURCE_FILTERS: usize = 32;
pub const MAX_KNOWLEDGE_ALLOWED_BACKENDS: usize = 64;
pub const MAX_KNOWLEDGE_CREDENTIAL_REFS: usize = 16;
pub const MAX_KNOWLEDGE_METADATA_ENTRIES: usize = 32;
pub const MAX_KNOWLEDGE_METADATA_KEY_BYTES: usize = 64;
pub const MAX_KNOWLEDGE_METADATA_VALUE_BYTES: usize = 512;
pub const MAX_KNOWLEDGE_TITLE_BYTES: usize = 512;
pub const MAX_KNOWLEDGE_URI_BYTES: usize = 2_048;
pub const MAX_KNOWLEDGE_EXCERPT_BYTES: usize = 16_384;
pub const MAX_KNOWLEDGE_RESULT_BYTES: usize = 262_144;
pub const MAX_KNOWLEDGE_DOCUMENT_BYTES: usize = 65_536;
pub const MAX_KNOWLEDGE_CONTENT_TYPE_BYTES: usize = 128;
pub const MAX_KNOWLEDGE_REASON_MESSAGE_BYTES: usize = 512;

fn validate_identifier(value: String, label: &str) -> Result<String> {
    if value.is_empty()
        || value.len() > MAX_KNOWLEDGE_ID_BYTES
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(anyhow!(
            "{label} must be 1-{MAX_KNOWLEDGE_ID_BYTES} ASCII alnum, dash, underscore, or dot characters"
        ));
    }
    Ok(value)
}

macro_rules! knowledge_identifier {
    ($name:ident, $label:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self> {
                Ok(Self(validate_identifier(value.into(), $label)?))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn heap_capacity(&self) -> usize {
                self.0.capacity()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

knowledge_identifier!(KnowledgeBackendId, "knowledge backend id");
knowledge_identifier!(KnowledgeSourceId, "knowledge source id");
knowledge_identifier!(KnowledgeDocumentId, "knowledge document id");
knowledge_identifier!(KnowledgeChunkId, "knowledge chunk id");
knowledge_identifier!(KnowledgeContentDigest, "knowledge content digest");
impl KnowledgeContentDigest {
    /// Construct the explicitly tagged SHA-256 format used by web citations.
    pub fn from_sha256_hex(hex: &str) -> Result<Self> {
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(anyhow!(
                "web content digest must be exactly 64 lowercase hexadecimal characters"
            ));
        }
        Ok(Self(format!("sha256:{hex}")))
    }
}
knowledge_identifier!(KnowledgeAdapterKind, "knowledge adapter kind");

macro_rules! knowledge_bounded_text {
    ($name:ident, $label:literal, $maximum:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self> {
                let value = value.into();
                validate_bounded_visible_text(&value, $label, $maximum)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn heap_capacity(&self) -> usize {
                self.0.capacity()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KnowledgeQueryText(String);

impl KnowledgeQueryText {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        validate_bounded_visible_text(&value, "knowledge query text", MAX_KNOWLEDGE_QUERY_BYTES)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

knowledge_bounded_text!(KnowledgeTitle, "knowledge title", MAX_KNOWLEDGE_TITLE_BYTES);
knowledge_bounded_text!(KnowledgeUri, "knowledge URI", MAX_KNOWLEDGE_URI_BYTES);
knowledge_bounded_text!(
    KnowledgeExcerpt,
    "knowledge excerpt",
    MAX_KNOWLEDGE_EXCERPT_BYTES
);
knowledge_bounded_text!(
    KnowledgeContentType,
    "knowledge content type",
    MAX_KNOWLEDGE_CONTENT_TYPE_BYTES
);
knowledge_bounded_text!(
    KnowledgeReasonMessage,
    "knowledge reason message",
    MAX_KNOWLEDGE_REASON_MESSAGE_BYTES
);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KnowledgeDocumentContent(String);

impl KnowledgeDocumentContent {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(anyhow!("knowledge document content must not be empty"));
        }
        if value.len() > MAX_KNOWLEDGE_DOCUMENT_BYTES {
            return Err(anyhow!(
                "knowledge document content exceeds {MAX_KNOWLEDGE_DOCUMENT_BYTES} bytes"
            ));
        }
        if value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
        {
            return Err(anyhow!(
                "knowledge document content contains unsupported control characters"
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KnowledgeMetadata(BTreeMap<String, String>);

impl KnowledgeMetadata {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn try_from_iter<K, V, I>(entries: I) -> Result<Self>
    where
        K: Into<String>,
        V: Into<String>,
        I: IntoIterator<Item = (K, V)>,
    {
        let mut values = BTreeMap::new();
        for (key, value) in entries {
            if values.len() >= MAX_KNOWLEDGE_METADATA_ENTRIES {
                return Err(anyhow!(
                    "knowledge metadata exceeds {MAX_KNOWLEDGE_METADATA_ENTRIES} entries"
                ));
            }
            let key = key.into();
            let value = value.into();
            validate_bounded_visible_text(
                &key,
                "knowledge metadata key",
                MAX_KNOWLEDGE_METADATA_KEY_BYTES,
            )?;
            validate_bounded_visible_text(
                &value,
                "knowledge metadata value",
                MAX_KNOWLEDGE_METADATA_VALUE_BYTES,
            )?;
            if values.insert(key, value).is_some() {
                return Err(anyhow!("knowledge metadata contains a duplicate key"));
            }
        }
        Ok(Self(values))
    }

    pub fn as_map(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeRequestOrigin {
    Prompt,
    Operator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeRequestScope {
    #[serde(skip)]
    retrieval_owner: Option<crate::RetrievalOwner>,
    workspace_id: WorkspaceId,
    authorization_root: PathBuf,
    session_id: Option<SessionId>,
    origin: KnowledgeRequestOrigin,
    allowed_backend_ids: BTreeSet<KnowledgeBackendId>,
}

impl KnowledgeRequestScope {
    pub fn from_trusted_context(
        workspace_id: WorkspaceId,
        authorization_root: PathBuf,
        session_id: Option<SessionId>,
        origin: KnowledgeRequestOrigin,
        allowed_backend_ids: impl IntoIterator<Item = KnowledgeBackendId>,
    ) -> Result<Self> {
        if workspace_id.0.trim().is_empty() {
            return Err(anyhow!("knowledge request workspace id must not be empty"));
        }
        if !authorization_root.is_absolute() {
            return Err(anyhow!(
                "knowledge request authorization root must be absolute"
            ));
        }

        let mut allowed = BTreeSet::new();
        for backend_id in allowed_backend_ids {
            if allowed.len() >= MAX_KNOWLEDGE_ALLOWED_BACKENDS {
                return Err(anyhow!(
                    "knowledge request scope exceeds {MAX_KNOWLEDGE_ALLOWED_BACKENDS} allowed backends"
                ));
            }
            if !allowed.insert(backend_id) {
                return Err(anyhow!(
                    "knowledge request scope contains duplicate backend ids"
                ));
            }
        }

        Ok(Self {
            workspace_id,
            authorization_root,
            session_id,
            origin,
            allowed_backend_ids: allowed,
            retrieval_owner: None,
        })
    }

    pub fn from_team_context(
        owner: crate::RetrievalOwner,
        authorization_root: PathBuf,
        allowed: impl IntoIterator<Item = KnowledgeBackendId>,
    ) -> Result<Self> {
        ensure!(
            owner.user_id != crate::UserId::local_single_user() && owner.project_id.is_some(),
            "knowledge.project_required"
        );
        let mut scope = Self::from_trusted_context(
            WorkspaceId(owner.workspace_id.clone()),
            authorization_root,
            Some(owner.session_id.clone()),
            KnowledgeRequestOrigin::Prompt,
            allowed,
        )?;
        scope.retrieval_owner = Some(owner);
        Ok(scope)
    }
    pub fn retrieval_owner(&self) -> Option<&crate::RetrievalOwner> {
        self.retrieval_owner.as_ref()
    }
    pub fn cache_namespace(&self) -> String {
        use sha2::{Digest, Sha256};
        self.retrieval_owner
            .as_ref()
            .map(|o| {
                let bytes = serde_json::to_vec(&(
                    o.user_id,
                    o.project_id,
                    &o.workspace_id,
                    &o.session_id,
                    &o.task_id,
                    &o.turn_id,
                    &o.authorization_digest,
                ))
                .expect("identity tuple serializes");
                format!("{:x}", Sha256::digest(bytes))
            })
            .unwrap_or_default()
    }
    pub fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }

    pub fn authorization_root(&self) -> &Path {
        &self.authorization_root
    }

    pub fn session_id(&self) -> Option<&SessionId> {
        self.session_id.as_ref()
    }

    pub fn origin(&self) -> KnowledgeRequestOrigin {
        self.origin
    }

    pub fn allowed_backend_ids(&self) -> &BTreeSet<KnowledgeBackendId> {
        &self.allowed_backend_ids
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeQuery {
    pub scope: KnowledgeRequestScope,
    pub text: KnowledgeQueryText,
    pub backend_ids: Vec<KnowledgeBackendId>,
    pub source_ids: Vec<KnowledgeSourceId>,
    pub metadata_filter: KnowledgeMetadata,
    pub top_k: usize,
    pub token_budget: usize,
    pub deadline: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KnowledgeReasonCode {
    BackendNoneConfigured,
    BackendInvalidConfig,
    BackendDisabled,
    BackendNotFound,
    BackendCredentialMissing,
    BackendTrustBlocked,
    BackendTimeout,
    BackendResponseLimitExceeded,
    BackendCheckReady,
    BackendFailed,
    SearchZeroMatch,
    SearchDegraded,
    SearchReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeReference {
    pub backend_id: KnowledgeBackendId,
    pub source_id: KnowledgeSourceId,
    pub document_id: KnowledgeDocumentId,
    pub chunk_id: Option<KnowledgeChunkId>,
    pub uri: Option<KnowledgeUri>,
    pub content_digest: Option<KnowledgeContentDigest>,
}

impl KnowledgeReference {
    pub fn heap_capacity(&self) -> usize {
        self.backend_id.heap_capacity()
            + self.source_id.heap_capacity()
            + self.document_id.heap_capacity()
            + self.chunk_id.as_ref().map_or(0, KnowledgeChunkId::heap_capacity)
            + self.uri.as_ref().map_or(0, KnowledgeUri::heap_capacity)
            + self
                .content_digest
                .as_ref()
                .map_or(0, KnowledgeContentDigest::heap_capacity)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct KnowledgeCandidateIdentity {
    pub backend_id: KnowledgeBackendId,
    pub source_id: KnowledgeSourceId,
    pub document_id: KnowledgeDocumentId,
    pub chunk_id: Option<KnowledgeChunkId>,
}

impl KnowledgeCandidateIdentity {
    pub fn from_reference(reference: &KnowledgeReference) -> Self {
        Self {
            backend_id: reference.backend_id.clone(),
            source_id: reference.source_id.clone(),
            document_id: reference.document_id.clone(),
            chunk_id: reference.chunk_id.clone(),
        }
    }

    pub fn context_candidate_id(&self) -> ContextCandidateId {
        let suffix = self.chunk_id.as_ref().map_or_else(
            || "document".to_owned(),
            |chunk_id| format!("chunk:{chunk_id}"),
        );
        ContextCandidateId::new(format!(
            "knowledge:{}:{}:{}:{suffix}",
            self.backend_id, self.source_id, self.document_id
        ))
        .expect("validated knowledge identity always produces a non-empty candidate id")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum KnowledgeDedupKey {
    ContentDigest(KnowledgeContentDigest),
    CanonicalUri(String),
    StableTuple(KnowledgeCandidateIdentity),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeCitation {
    pub reference: KnowledgeReference,
    pub title: KnowledgeTitle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeRelevance {
    pub backend_rank: u32,
    pub score_millis: Option<u16>,
}

impl KnowledgeRelevance {
    pub fn new(backend_rank: u32, score_millis: Option<u16>) -> Result<Self> {
        if backend_rank == 0 {
            return Err(anyhow!("knowledge backend rank must be at least 1"));
        }
        if score_millis.is_some_and(|score| score > 1_000) {
            return Err(anyhow!(
                "knowledge relevance score_millis must not exceed 1000"
            ));
        }
        Ok(Self {
            backend_rank,
            score_millis,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeFreshness {
    pub updated_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeHit {
    pub citation: KnowledgeCitation,
    pub excerpt: KnowledgeExcerpt,
    pub relevance: KnowledgeRelevance,
    pub freshness: KnowledgeFreshness,
    pub metadata: KnowledgeMetadata,
}

impl KnowledgeHit {
    fn estimated_payload_bytes(&self) -> usize {
        let reference = &self.citation.reference;
        let identity_bytes = reference.backend_id.as_str().len()
            + reference.source_id.as_str().len()
            + reference.document_id.as_str().len()
            + reference
                .chunk_id
                .as_ref()
                .map_or(0, |value| value.as_str().len())
            + reference
                .uri
                .as_ref()
                .map_or(0, |value| value.as_str().len())
            + reference
                .content_digest
                .as_ref()
                .map_or(0, |value| value.as_str().len());
        let metadata_bytes = self
            .metadata
            .as_map()
            .iter()
            .fold(0usize, |total, (key, value)| {
                total.saturating_add(key.len()).saturating_add(value.len())
            });
        identity_bytes
            .saturating_add(self.citation.title.as_str().len())
            .saturating_add(self.excerpt.as_str().len())
            .saturating_add(metadata_bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeDocument {
    pub citation: KnowledgeCitation,
    pub content: KnowledgeDocumentContent,
    pub content_type: Option<KnowledgeContentType>,
    pub freshness: KnowledgeFreshness,
    pub metadata: KnowledgeMetadata,
}

/// Optional typed fetch failure evidence; `None` retains its unavailable meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeFetchError {
    ResourceChanged,
}
impl fmt::Display for KnowledgeFetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("knowledge.resource_changed")
    }
}
impl std::error::Error for KnowledgeFetchError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeSearchState {
    Ready,
    ZeroMatch,
    Degraded,
    Blocked,
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSearchDiagnostics {
    /// Safe correlation only; never a provider reference or response message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_request_id: Option<String>,
    pub state: KnowledgeSearchState,
    pub reason_code: KnowledgeReasonCode,
    pub message: Option<KnowledgeReasonMessage>,
    pub candidate_count: usize,
    pub returned_count: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSearchResult {
    pub hits: Vec<KnowledgeHit>,
    pub diagnostics: KnowledgeSearchDiagnostics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeBackendCapabilities {
    pub keyword: bool,
    pub vector: bool,
    pub hybrid: bool,
    pub metadata_filter: bool,
    pub fetch: bool,
    pub freshness: bool,
    pub citations: bool,
    pub max_query_bytes: usize,
    pub max_top_k: usize,
    pub max_result_count: usize,
    pub max_result_bytes: usize,
}

impl KnowledgeBackendCapabilities {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        keyword: bool,
        vector: bool,
        hybrid: bool,
        metadata_filter: bool,
        fetch: bool,
        freshness: bool,
        citations: bool,
        max_query_bytes: usize,
        max_top_k: usize,
        max_result_count: usize,
        max_result_bytes: usize,
    ) -> Result<Self> {
        if !(1..=MAX_KNOWLEDGE_QUERY_BYTES).contains(&max_query_bytes) {
            return Err(anyhow!(
                "knowledge capability max_query_bytes must be between 1 and {MAX_KNOWLEDGE_QUERY_BYTES}"
            ));
        }
        if !(1..=MAX_KNOWLEDGE_TOP_K).contains(&max_top_k) {
            return Err(anyhow!(
                "knowledge capability max_top_k must be between 1 and {MAX_KNOWLEDGE_TOP_K}"
            ));
        }
        if !(1..=MAX_KNOWLEDGE_TOP_K).contains(&max_result_count) {
            return Err(anyhow!(
                "knowledge capability max_result_count must be between 1 and {MAX_KNOWLEDGE_TOP_K}"
            ));
        }
        if !(1..=MAX_KNOWLEDGE_RESULT_BYTES).contains(&max_result_bytes) {
            return Err(anyhow!(
                "knowledge capability max_result_bytes must be between 1 and {MAX_KNOWLEDGE_RESULT_BYTES}"
            ));
        }
        Ok(Self {
            keyword,
            vector,
            hybrid,
            metadata_filter,
            fetch,
            freshness,
            citations,
            max_query_bytes,
            max_top_k,
            max_result_count,
            max_result_bytes,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgePromptRetrievalPolicy {
    Disabled,
    Automatic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeBackendPolicy {
    pub enabled: bool,
    pub required: bool,
    pub prompt_retrieval: KnowledgePromptRetrievalPolicy,
}

impl Default for KnowledgeBackendPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeBackendSourceScope {
    Profile,
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KnowledgeBackendLocation {
    FilesystemRoot(PathBuf),
    Endpoint(KnowledgeUri),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeBackendAccessPolicy {
    pub allow_network: bool,
    pub allow_local_process: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeBackendDescriptor {
    pub backend_id: KnowledgeBackendId,
    pub display_name: KnowledgeTitle,
    pub adapter_kind: KnowledgeAdapterKind,
    pub policy: KnowledgeBackendPolicy,
    pub location: KnowledgeBackendLocation,
    pub source_scope: KnowledgeBackendSourceScope,
    pub credential_refs: Vec<CredentialReference>,
    pub trust_policy_id: Option<ExternalSourceTrustPolicyId>,
    pub access_policy: KnowledgeBackendAccessPolicy,
    pub capabilities: KnowledgeBackendCapabilities,
}

impl KnowledgeBackendDescriptor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        backend_id: KnowledgeBackendId,
        display_name: KnowledgeTitle,
        adapter_kind: KnowledgeAdapterKind,
        policy: KnowledgeBackendPolicy,
        location: KnowledgeBackendLocation,
        source_scope: KnowledgeBackendSourceScope,
        credential_refs: Vec<CredentialReference>,
        trust_policy_id: Option<ExternalSourceTrustPolicyId>,
        access_policy: KnowledgeBackendAccessPolicy,
        capabilities: KnowledgeBackendCapabilities,
    ) -> Result<Self> {
        if credential_refs.len() > MAX_KNOWLEDGE_CREDENTIAL_REFS {
            return Err(anyhow!(
                "knowledge backend descriptor exceeds {MAX_KNOWLEDGE_CREDENTIAL_REFS} credential references"
            ));
        }
        let unique_refs = credential_refs
            .iter()
            .map(CredentialReference::as_str)
            .collect::<BTreeSet<_>>();
        if unique_refs.len() != credential_refs.len() {
            return Err(anyhow!(
                "knowledge backend descriptor contains duplicate credential references"
            ));
        }
        if matches!(&location, KnowledgeBackendLocation::FilesystemRoot(root) if !root.is_absolute())
        {
            return Err(anyhow!(
                "knowledge backend filesystem root must be absolute"
            ));
        }
        Ok(Self {
            backend_id,
            display_name,
            adapter_kind,
            policy,
            location,
            source_scope,
            credential_refs,
            trust_policy_id,
            access_policy,
            capabilities,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeStaticValidationError {
    pub backend_id: Option<KnowledgeBackendId>,
    pub reason_code: KnowledgeReasonCode,
    pub message: KnowledgeReasonMessage,
}

impl KnowledgeSearchResult {
    pub fn new(hits: Vec<KnowledgeHit>, diagnostics: KnowledgeSearchDiagnostics) -> Result<Self> {
        if hits.len() > MAX_KNOWLEDGE_TOP_K {
            return Err(anyhow!(
                "knowledge search result exceeds {MAX_KNOWLEDGE_TOP_K} hits"
            ));
        }
        let estimated_result_bytes = hits.iter().fold(0usize, |total, hit| {
            total.saturating_add(hit.estimated_payload_bytes())
        });
        if estimated_result_bytes > MAX_KNOWLEDGE_RESULT_BYTES {
            return Err(anyhow!(
                "knowledge search result exceeds {MAX_KNOWLEDGE_RESULT_BYTES} bytes"
            ));
        }
        if diagnostics
            .backend_request_id
            .as_deref()
            .is_some_and(|s| !KnowledgeBackendFailure::allowed_request_id(s))
        {
            return Err(anyhow!("invalid knowledge correlation identifier"));
        }
        if diagnostics.returned_count != hits.len() {
            return Err(anyhow!(
                "knowledge search returned_count must equal the hit count"
            ));
        }
        if diagnostics.candidate_count < diagnostics.returned_count {
            return Err(anyhow!(
                "knowledge search candidate_count must not be less than returned_count"
            ));
        }

        let state_is_valid = match diagnostics.state {
            KnowledgeSearchState::Ready => {
                diagnostics.reason_code == KnowledgeReasonCode::SearchReady
            }
            KnowledgeSearchState::ZeroMatch => {
                hits.is_empty()
                    && diagnostics.returned_count == 0
                    && diagnostics.reason_code == KnowledgeReasonCode::SearchZeroMatch
            }
            KnowledgeSearchState::Degraded => {
                diagnostics.reason_code == KnowledgeReasonCode::SearchDegraded
            }
            KnowledgeSearchState::Timeout => {
                diagnostics.reason_code == KnowledgeReasonCode::BackendTimeout
            }
            KnowledgeSearchState::Blocked => matches!(
                diagnostics.reason_code,
                KnowledgeReasonCode::BackendDisabled
                    | KnowledgeReasonCode::BackendNotFound
                    | KnowledgeReasonCode::BackendCredentialMissing
                    | KnowledgeReasonCode::BackendTrustBlocked
                    | KnowledgeReasonCode::BackendFailed
            ),
        };
        if !state_is_valid {
            return Err(anyhow!(
                "knowledge search state and reason code are inconsistent"
            ));
        }

        Ok(Self { hits, diagnostics })
    }
}

impl KnowledgeReasonCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BackendNoneConfigured => "knowledge.backend.none_configured",
            Self::BackendInvalidConfig => "knowledge.backend.invalid_config",
            Self::BackendDisabled => "knowledge.backend.disabled",
            Self::BackendNotFound => "knowledge.backend.not_found",
            Self::BackendCredentialMissing => "knowledge.backend.credential_missing",
            Self::BackendTrustBlocked => "knowledge.backend.trust_blocked",
            Self::BackendTimeout => "knowledge.backend.timeout",
            Self::BackendResponseLimitExceeded => "knowledge.backend.response_limit_exceeded",
            Self::BackendCheckReady => "knowledge.backend.check_ready",
            Self::BackendFailed => "knowledge.backend.failed",
            Self::SearchZeroMatch => "knowledge.search.zero_match",
            Self::SearchDegraded => "knowledge.search.degraded",
            Self::SearchReady => "knowledge.search.ready",
        }
    }

    pub fn from_code_lossy(value: &str) -> Self {
        match value {
            "knowledge.backend.none_configured" => Self::BackendNoneConfigured,
            "knowledge.backend.invalid_config" => Self::BackendInvalidConfig,
            "knowledge.backend.disabled" => Self::BackendDisabled,
            "knowledge.backend.not_found" => Self::BackendNotFound,
            "knowledge.backend.credential_missing" => Self::BackendCredentialMissing,
            "knowledge.backend.trust_blocked" => Self::BackendTrustBlocked,
            "knowledge.backend.timeout" => Self::BackendTimeout,
            "knowledge.backend.response_limit_exceeded" => Self::BackendResponseLimitExceeded,
            "knowledge.backend.check_ready" => Self::BackendCheckReady,
            "knowledge.search.zero_match" => Self::SearchZeroMatch,
            "knowledge.search.degraded" => Self::SearchDegraded,
            "knowledge.search.ready" => Self::SearchReady,
            _ => Self::BackendFailed,
        }
    }
}

impl KnowledgeQuery {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        scope: KnowledgeRequestScope,
        text: KnowledgeQueryText,
        backend_ids: Vec<KnowledgeBackendId>,
        source_ids: Vec<KnowledgeSourceId>,
        metadata_filter: KnowledgeMetadata,
        top_k: usize,
        token_budget: usize,
        deadline: OffsetDateTime,
    ) -> Result<Self> {
        validate_filter_count(
            "knowledge backend filter",
            backend_ids.len(),
            MAX_KNOWLEDGE_BACKEND_FILTERS,
        )?;
        validate_filter_count(
            "knowledge source filter",
            source_ids.len(),
            MAX_KNOWLEDGE_SOURCE_FILTERS,
        )?;
        ensure_unique("knowledge backend filter", &backend_ids)?;
        ensure_unique("knowledge source filter", &source_ids)?;
        if backend_ids
            .iter()
            .any(|backend_id| !scope.allowed_backend_ids.contains(backend_id))
        {
            return Err(anyhow!(
                "knowledge backend filter exceeds the request scope allowlist"
            ));
        }
        if !(1..=MAX_KNOWLEDGE_TOP_K).contains(&top_k) {
            return Err(anyhow!(
                "knowledge top_k must be between 1 and {MAX_KNOWLEDGE_TOP_K}"
            ));
        }
        if !(1..=MAX_KNOWLEDGE_TOKEN_BUDGET).contains(&token_budget) {
            return Err(anyhow!(
                "knowledge token budget must be between 1 and {MAX_KNOWLEDGE_TOKEN_BUDGET}"
            ));
        }

        Ok(Self {
            scope,
            text,
            backend_ids,
            source_ids,
            metadata_filter,
            top_k,
            token_budget,
            deadline,
        })
    }
}

fn validate_filter_count(label: &str, count: usize, maximum: usize) -> Result<()> {
    if count > maximum {
        return Err(anyhow!("{label} exceeds {maximum} entries"));
    }
    Ok(())
}

fn ensure_unique<T>(label: &str, values: &[T]) -> Result<()>
where
    T: Ord + Clone,
{
    let unique = values.iter().cloned().collect::<BTreeSet<_>>();
    if unique.len() != values.len() {
        return Err(anyhow!("{label} contains duplicates"));
    }
    Ok(())
}

fn validate_bounded_visible_text(value: &str, label: &str, max_bytes: usize) -> Result<()> {
    if value.trim().is_empty() {
        return Err(anyhow!("{label} must not be empty"));
    }
    if value.len() > max_bytes {
        return Err(anyhow!("{label} exceeds {max_bytes} bytes"));
    }
    if value.chars().any(char::is_control) {
        return Err(anyhow!("{label} contains control characters"));
    }
    Ok(())
}

/// Safe, typed evidence from remote knowledge adapters. Never retains response bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeBackendFailureKind {
    CredentialMissing,
    Authentication,
    ScopeDenied,
    IndexNotReady,
    CapacityExceeded,
    ModelUnavailable,
    BackendUnavailable,
    Timeout,
    IncompatibleContract,
    InstanceMismatch,
    InvalidResponse,
    ResponseLimit,
    UnsupportedFilter,
    BindingUnavailable,
}

#[derive(Clone, PartialEq, Eq)]
pub struct KnowledgeBackendFailure {
    pub kind: KnowledgeBackendFailureKind,
    pub http_status: Option<u16>,
    pub remote_code: Option<String>,
    pub request_id: Option<String>,
}
impl KnowledgeBackendFailure {
    pub fn new(kind: KnowledgeBackendFailureKind) -> Self {
        Self {
            kind,
            http_status: None,
            remote_code: None,
            request_id: None,
        }
    }
    pub fn with_remote_context(mut self, status: u16, code: &str, request_id: &str) -> Self {
        self.http_status = Some(status);
        self.remote_code = Self::allowed_code(code).then(|| code.to_owned());
        self.request_id = Self::allowed_request_id(request_id).then(|| request_id.to_owned());
        self
    }
    fn allowed_code(code: &str) -> bool {
        matches!(
            code,
            "authentication_required"
                | "scope_denied"
                | "resource_unavailable"
                | "index_not_ready"
                | "citation_mismatch"
                | "invalid_request"
                | "capacity_exceeded"
                | "model_unavailable"
                | "backend_unavailable"
                | "deadline_exceeded"
        )
    }
    pub fn allowed_request_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    }
    pub fn reason_code(&self) -> KnowledgeReasonCode {
        use KnowledgeBackendFailureKind::*;
        match self.kind {
            CredentialMissing | Authentication => KnowledgeReasonCode::BackendCredentialMissing,
            ScopeDenied => KnowledgeReasonCode::BackendTrustBlocked,
            Timeout => KnowledgeReasonCode::BackendTimeout,
            ResponseLimit => KnowledgeReasonCode::BackendResponseLimitExceeded,
            _ => KnowledgeReasonCode::BackendFailed,
        }
    }
}
impl fmt::Debug for KnowledgeBackendFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnowledgeBackendFailure")
            .field("kind", &self.kind)
            .field("http_status", &self.http_status)
            .field(
                "remote_code",
                &self
                    .remote_code
                    .as_deref()
                    .filter(|s| Self::allowed_code(s)),
            )
            .field(
                "request_id",
                &self
                    .request_id
                    .as_deref()
                    .filter(|s| Self::allowed_request_id(s)),
            )
            .finish()
    }
}
impl fmt::Display for KnowledgeBackendFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}
impl std::error::Error for KnowledgeBackendFailure {}
