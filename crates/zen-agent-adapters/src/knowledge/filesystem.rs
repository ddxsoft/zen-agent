use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendCapabilities, KnowledgeBackendDescriptor,
    KnowledgeBackendLocation, KnowledgeBackendSourceScope, KnowledgeCitation,
    KnowledgeContentDigest, KnowledgeContentType, KnowledgeDocument, KnowledgeDocumentContent,
    KnowledgeDocumentId, KnowledgeFreshness, KnowledgeMetadata, KnowledgeQuery,
    KnowledgeReasonCode, KnowledgeReasonMessage, KnowledgeReference, KnowledgeSearchDiagnostics,
    KnowledgeSearchResult, KnowledgeSearchState, KnowledgeSourceId,
};
use zen_agent_ports::{
    KnowledgeBackendCheckPort, KnowledgeCheckLatencyBucket, KnowledgeCheckProbe,
    KnowledgeCheckState, KnowledgeRetrieverPort,
};

use super::{
    filesystem_rank::rank_filesystem_chunks,
    filesystem_scan::{
        allowed_extension, discover_files, document_title, excluded_relative_path, extract_chunks,
        metadata_is_reparse_point, normalize_content, percent_encode_relative_path, sha256_hex,
        split_document_chunks, FilesystemContentReader, TokioFilesystemContentReader,
        MAX_FILESYSTEM_CHUNKS_PER_FILE, MAX_FILESYSTEM_FILE_BYTES,
    },
};

const CONFIGURATION_REJECTED: &str = "filesystem knowledge backend configuration rejected";
const SCOPE_REJECTED: &str = "filesystem knowledge scope rejected";
const SCAN_OMITTED: &str = "filesystem knowledge scan omitted entries";

#[derive(Clone)]
pub struct FilesystemKnowledgeRetriever {
    descriptor: KnowledgeBackendDescriptor,
    authorization_root: PathBuf,
    backend_root: PathBuf,
}

pub fn filesystem_knowledge_capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, false, true, true, true, 4_096, 50, 50, 262_144,
    )
    .expect("filesystem capability constants are valid")
}

impl FilesystemKnowledgeRetriever {
    pub fn new(
        descriptor: KnowledgeBackendDescriptor,
        authorization_root: PathBuf,
    ) -> Result<Self> {
        let (authorization_root, backend_root) =
            validated_filesystem_roots(&descriptor, authorization_root)?;
        Ok(Self {
            descriptor,
            authorization_root,
            backend_root,
        })
    }

    fn validate_query_scope(&self, query: &KnowledgeQuery) -> Result<()> {
        let request_root =
            std::fs::canonicalize(query.scope.authorization_root()).map_err(|_| scope_error())?;
        if request_root != self.authorization_root
            || !query
                .scope
                .allowed_backend_ids()
                .contains(&self.descriptor.backend_id)
            || query
                .backend_ids
                .iter()
                .any(|backend_id| backend_id != &self.descriptor.backend_id)
        {
            return Err(scope_error());
        }
        Ok(())
    }

    async fn fetch_validated(&self, reference: &KnowledgeReference) -> Option<KnowledgeDocument> {
        if reference.backend_id != self.descriptor.backend_id {
            return None;
        }
        let chunk_id = reference.chunk_id.as_ref()?;
        let uri = reference.uri.as_ref()?;
        let prefix = format!("knowledge://{}/", self.descriptor.backend_id);
        let encoded = uri.as_str().strip_prefix(&prefix)?;
        let (encoded_path, fragment) = encoded.rsplit_once('#')?;
        if fragment != chunk_id.as_str() {
            return None;
        }
        let relative = percent_decode_relative_path(encoded_path)?;
        if !allowed_extension(&relative) || excluded_relative_path(&relative) {
            return None;
        }
        let relative_path = Path::new(&relative);
        if relative_path.is_absolute()
            || relative_path.components().any(|component| {
                matches!(
                    component,
                    Component::Prefix(_)
                        | Component::RootDir
                        | Component::ParentDir
                        | Component::CurDir
                )
            })
        {
            return None;
        }
        let joined = self.backend_root.join(relative_path);
        let metadata = std::fs::symlink_metadata(&joined).ok()?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata_is_reparse_point(&metadata)
            || metadata.len() > MAX_FILESYSTEM_FILE_BYTES as u64
        {
            return None;
        }
        let canonical = std::fs::canonicalize(&joined).ok()?;
        if !canonical.starts_with(&self.authorization_root)
            || !canonical.starts_with(&self.backend_root)
        {
            return None;
        }
        let bytes = TokioFilesystemContentReader
            .read_bounded(&canonical, MAX_FILESYSTEM_FILE_BYTES)
            .await
            .ok()?;
        if bytes.len() > MAX_FILESYSTEM_FILE_BYTES || bytes.len() as u64 != metadata.len() {
            return None;
        }
        let content = normalize_content(bytes)?;
        let identity_hash = sha256_hex(relative.as_bytes());
        let source_id = KnowledgeSourceId::new(format!("fs-{}", &identity_hash[..32])).ok()?;
        let document_id = KnowledgeDocumentId::new(format!("doc-{}", &identity_hash[..32])).ok()?;
        let digest = KnowledgeContentDigest::new(sha256_hex(content.as_bytes())).ok()?;
        let expected_uri = format!(
            "knowledge://{}/{}#{}",
            self.descriptor.backend_id,
            percent_encode_relative_path(&relative),
            chunk_id
        );
        if reference.source_id != source_id
            || reference.document_id != document_id
            || reference.content_digest.as_ref() != Some(&digest)
            || uri.as_str() != expected_uri
        {
            return None;
        }
        if !split_document_chunks(&relative, &content)
            .iter()
            .take(MAX_FILESYSTEM_CHUNKS_PER_FILE)
            .enumerate()
            .any(|(index, _)| chunk_id.as_str() == format!("chunk-{:04}", index + 1))
        {
            return None;
        }
        let title = document_title(&relative, &content)?;
        let content_type = Path::new(&relative)
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(|extension| {
                KnowledgeContentType::new(if extension.eq_ignore_ascii_case("txt") {
                    "text/plain; charset=utf-8"
                } else {
                    "text/markdown; charset=utf-8"
                })
                .ok()
            });
        Some(KnowledgeDocument {
            citation: KnowledgeCitation {
                reference: reference.clone(),
                title,
            },
            content: KnowledgeDocumentContent::new(content).ok()?,
            content_type,
            freshness: KnowledgeFreshness {
                updated_at: metadata.modified().ok().map(OffsetDateTime::from),
            },
            metadata: KnowledgeMetadata::try_from_iter([("relative_path", relative)]).ok()?,
        })
    }
}

#[derive(Clone)]
pub struct FilesystemKnowledgeBackendChecker {
    descriptor: KnowledgeBackendDescriptor,
    authorization_root: PathBuf,
    backend_root: PathBuf,
}

impl FilesystemKnowledgeBackendChecker {
    pub fn new(
        descriptor: KnowledgeBackendDescriptor,
        authorization_root: PathBuf,
    ) -> Result<Self> {
        let (authorization_root, backend_root) =
            validated_filesystem_roots(&descriptor, authorization_root)?;
        Ok(Self {
            descriptor,
            authorization_root,
            backend_root,
        })
    }
}

#[async_trait]
impl KnowledgeBackendCheckPort for FilesystemKnowledgeBackendChecker {
    async fn check_backend(
        &self,
        scope: &zen_agent_domain::KnowledgeRequestScope,
        backend_id: &zen_agent_domain::KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        let started = Instant::now();
        let request_root =
            std::fs::canonicalize(scope.authorization_root()).map_err(|_| scope_error())?;
        if backend_id != &self.descriptor.backend_id
            || request_root != self.authorization_root
            || !scope.allowed_backend_ids().contains(backend_id)
        {
            return Err(scope_error());
        }
        let mut entries = tokio::fs::read_dir(&self.backend_root).await?;
        let inspected_count = u32::from(entries.next_entry().await?.is_some());
        Ok(KnowledgeCheckProbe {
            state: KnowledgeCheckState::Ready,
            reason_code: KnowledgeReasonCode::BackendCheckReady,
            inspected_count,
            readable_count: inspected_count,
            failure_count: 0,
            latency_bucket: check_latency_bucket(started.elapsed()),
        })
    }
}

fn validated_filesystem_roots(
    descriptor: &KnowledgeBackendDescriptor,
    authorization_root: PathBuf,
) -> Result<(PathBuf, PathBuf)> {
    let configured_root = match &descriptor.location {
        KnowledgeBackendLocation::FilesystemRoot(root) => root,
        KnowledgeBackendLocation::Endpoint(_) => return Err(configuration_error()),
    };
    let maximum = filesystem_knowledge_capabilities();
    let capabilities = &descriptor.capabilities;
    let supported_capabilities = capabilities.keyword
        && !capabilities.vector
        && !capabilities.hybrid
        && !capabilities.metadata_filter
        && capabilities.fetch
        && capabilities.freshness
        && capabilities.citations
        && capabilities.max_query_bytes <= maximum.max_query_bytes
        && capabilities.max_top_k <= maximum.max_top_k
        && capabilities.max_result_count <= maximum.max_result_count
        && capabilities.max_result_bytes <= maximum.max_result_bytes;
    if descriptor.adapter_kind != KnowledgeAdapterKind::new("filesystem").expect("valid kind")
        || !matches!(
            descriptor.source_scope,
            KnowledgeBackendSourceScope::Profile | KnowledgeBackendSourceScope::Workspace
        )
        || !descriptor.credential_refs.is_empty()
        || descriptor.access_policy.allow_network
        || descriptor.access_policy.allow_local_process
        || !supported_capabilities
    {
        return Err(configuration_error());
    }

    let authorization_root =
        std::fs::canonicalize(authorization_root).map_err(|_| configuration_error())?;
    let backend_root = std::fs::canonicalize(configured_root).map_err(|_| configuration_error())?;
    if !authorization_root.is_dir()
        || !backend_root.is_dir()
        || !backend_root.starts_with(&authorization_root)
    {
        return Err(configuration_error());
    }
    Ok((authorization_root, backend_root))
}

fn check_latency_bucket(elapsed: std::time::Duration) -> KnowledgeCheckLatencyBucket {
    if elapsed < std::time::Duration::from_millis(10) {
        KnowledgeCheckLatencyBucket::Under10Ms
    } else if elapsed < std::time::Duration::from_millis(50) {
        KnowledgeCheckLatencyBucket::Under50Ms
    } else if elapsed < std::time::Duration::from_millis(200) {
        KnowledgeCheckLatencyBucket::Under200Ms
    } else if elapsed < std::time::Duration::from_secs(1) {
        KnowledgeCheckLatencyBucket::UnderOneSecond
    } else {
        KnowledgeCheckLatencyBucket::AtLeastOneSecond
    }
}

fn configuration_error() -> anyhow::Error {
    anyhow!(CONFIGURATION_REJECTED)
}

fn scope_error() -> anyhow::Error {
    anyhow!(SCOPE_REJECTED)
}

fn timeout_result() -> Result<KnowledgeSearchResult> {
    KnowledgeSearchResult::new(
        Vec::new(),
        KnowledgeSearchDiagnostics {
            backend_request_id: None,
            state: KnowledgeSearchState::Timeout,
            reason_code: KnowledgeReasonCode::BackendTimeout,
            message: None,
            candidate_count: 0,
            returned_count: 0,
            truncated: false,
        },
    )
}

#[async_trait]
impl KnowledgeRetrieverPort for FilesystemKnowledgeRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(self.descriptor.capabilities.clone())
    }

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.validate_query_scope(&query)?;
        if query.deadline <= OffsetDateTime::now_utc() {
            return timeout_result();
        }
        let report =
            discover_files(&self.authorization_root, &self.backend_root, query.deadline).await;
        if report.timed_out {
            return timeout_result();
        }
        let extraction = extract_chunks(
            self.descriptor.backend_id.as_str(),
            &report,
            query.deadline,
            &TokioFilesystemContentReader,
        )
        .await;
        if extraction.timed_out {
            return timeout_result();
        }
        let ranked = rank_filesystem_chunks(&self.descriptor, extraction.chunks, &query);
        let omitted = report.omission_count > 0 || extraction.omission_count > 0;
        let (state, reason_code, message) = if omitted {
            (
                KnowledgeSearchState::Degraded,
                KnowledgeReasonCode::SearchDegraded,
                Some(KnowledgeReasonMessage::new(SCAN_OMITTED)?),
            )
        } else if ranked.hits.is_empty() {
            (
                KnowledgeSearchState::ZeroMatch,
                KnowledgeReasonCode::SearchZeroMatch,
                None,
            )
        } else {
            (
                KnowledgeSearchState::Ready,
                KnowledgeReasonCode::SearchReady,
                None,
            )
        };
        let returned_count = ranked.hits.len();
        KnowledgeSearchResult::new(
            ranked.hits,
            KnowledgeSearchDiagnostics {
                backend_request_id: None,
                state,
                reason_code,
                message,
                candidate_count: ranked.candidate_count,
                returned_count,
                truncated: report.truncated || extraction.truncated || ranked.truncated,
            },
        )
    }

    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(self.fetch_validated(&reference).await)
    }
}

fn percent_decode_relative_path(encoded: &str) -> Option<String> {
    if encoded.is_empty() || encoded.contains('\\') || encoded.as_bytes().contains(&0) {
        return None;
    }
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let decoded = String::from_utf8(decoded).ok()?;
    if decoded.contains('\\')
        || decoded.contains('\0')
        || decoded.split('/').any(|component| {
            component.is_empty() || matches!(component, "." | "..") || component.contains(':')
        })
    {
        return None;
    }
    Some(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
