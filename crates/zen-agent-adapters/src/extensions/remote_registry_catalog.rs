use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    McpRegistryCandidate, McpRegistryCandidateInput, McpRegistryCandidateState,
    McpRegistryReasonCode, McpTransport, RemoteCatalogEntryKind,
    RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState, RemoteRegistryReasonCode,
    RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig,
};

/// Allowlisted trust anchors for one governed MCP registry index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryIndexAllowlist {
    registry_id: String,
    index_url: String,
    root_key_id: String,
    root_public_key: Vec<u8>,
    publisher_public_keys: BTreeMap<String, Vec<u8>>,
}

impl McpRegistryIndexAllowlist {
    pub fn new(
        registry_id: impl Into<String>,
        index_url: impl Into<String>,
        root_key_id: impl Into<String>,
        root_public_key: Vec<u8>,
        publisher_public_keys: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        Self {
            registry_id: registry_id.into(),
            index_url: index_url.into(),
            root_key_id: root_key_id.into(),
            root_public_key,
            publisher_public_keys,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpRegistryVerificationStatus {
    Verified,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpRegistryVerificationEvidence {
    pub registry_id: String,
    pub index_digest: String,
    pub root_key_id: String,
    pub publisher_key_id: String,
    pub manifest_digest: String,
    pub artifact_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRegistryVerificationOutcome {
    status: McpRegistryVerificationStatus,
    reason_code: McpRegistryReasonCode,
    candidates: Vec<McpRegistryCandidate>,
    evidence: Vec<McpRegistryVerificationEvidence>,
}

impl McpRegistryVerificationOutcome {
    pub fn status(&self) -> McpRegistryVerificationStatus {
        self.status
    }

    pub fn reason_code(&self) -> &'static str {
        self.reason_code.as_str()
    }

    pub fn candidate(&self) -> Option<&McpRegistryCandidate> {
        self.candidates.first()
    }

    pub fn candidates(&self) -> &[McpRegistryCandidate] {
        &self.candidates
    }

    pub fn evidence(&self) -> &[McpRegistryVerificationEvidence] {
        &self.evidence
    }
}

#[derive(Debug, Deserialize)]
struct RawMcpRegistryIndexEnvelope {
    registry_id: String,
    root_key_id: String,
    canonical_payload: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
struct RawMcpRegistryIndexPayload {
    registry_id: String,
    publisher_keys: Vec<RawMcpRegistryPublisherKey>,
    entries: Vec<RawMcpRegistryEntry>,
}

#[derive(Debug, Deserialize)]
struct RawMcpRegistryPublisherKey {
    key_id: String,
    public_key: String,
}

#[derive(Debug, Deserialize)]
struct RawMcpRegistryEntry {
    server_package_id: String,
    version: String,
    publisher_key_id: String,
    manifest: String,
    manifest_digest: String,
    transport: String,
    #[serde(default)]
    artifact_reference: Option<String>,
    #[serde(default)]
    artifact: Option<String>,
    #[serde(default)]
    artifact_digest: Option<String>,
}

/// Verifies a signed MCP registry index without persisting its raw contents.
pub fn verify_signed_mcp_registry_index(
    allowlist: &McpRegistryIndexAllowlist,
    index_url: &str,
    index_bytes: &[u8],
) -> McpRegistryVerificationOutcome {
    if !index_url.starts_with("https://") || index_url != allowlist.index_url {
        return rejected(McpRegistryReasonCode::RegistryNotAllowed);
    }

    let Ok(envelope) = serde_json::from_slice::<RawMcpRegistryIndexEnvelope>(index_bytes) else {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    };
    if envelope.registry_id != allowlist.registry_id {
        return rejected(McpRegistryReasonCode::RegistryNotAllowed);
    }
    if envelope.root_key_id != allowlist.root_key_id {
        return rejected(McpRegistryReasonCode::RegistryKeyUnknown);
    }

    let Ok(root_key) = verifying_key(&allowlist.root_public_key) else {
        return rejected(McpRegistryReasonCode::RegistryKeyUnknown);
    };
    let Ok(canonical_payload) = BASE64.decode(envelope.canonical_payload) else {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    };
    let Ok(signature_bytes) = BASE64.decode(envelope.signature) else {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    };
    let Ok(signature) = Signature::from_slice(&signature_bytes) else {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    };
    if root_key.verify(&canonical_payload, &signature).is_err() {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    }

    let Ok(payload) = serde_json::from_slice::<RawMcpRegistryIndexPayload>(&canonical_payload)
    else {
        return rejected(McpRegistryReasonCode::SignatureInvalid);
    };
    if payload.registry_id != allowlist.registry_id {
        return rejected(McpRegistryReasonCode::RegistryNotAllowed);
    }

    let publisher_keys = payload
        .publisher_keys
        .into_iter()
        .map(|key| (key.key_id, key.public_key))
        .collect::<BTreeMap<_, _>>();
    let mut candidates = Vec::with_capacity(payload.entries.len());
    let mut evidence = Vec::with_capacity(payload.entries.len());
    for entry in payload.entries {
        let Some(expected_publisher_key) =
            allowlist.publisher_public_keys.get(&entry.publisher_key_id)
        else {
            return rejected(McpRegistryReasonCode::PublisherKeyUnknown);
        };
        let Some(declared_publisher_key) = publisher_keys.get(&entry.publisher_key_id) else {
            return rejected(McpRegistryReasonCode::PublisherKeyUnknown);
        };
        let Ok(declared_publisher_key) = BASE64.decode(declared_publisher_key) else {
            return rejected(McpRegistryReasonCode::PublisherKeyUnknown);
        };
        if &declared_publisher_key != expected_publisher_key
            || verifying_key(&declared_publisher_key).is_err()
        {
            return rejected(McpRegistryReasonCode::PublisherKeyUnknown);
        }

        let Ok(manifest) = BASE64.decode(entry.manifest) else {
            return rejected(McpRegistryReasonCode::DigestMismatch);
        };
        if sha256_prefixed(&manifest) != entry.manifest_digest {
            return rejected(McpRegistryReasonCode::DigestMismatch);
        }
        let Ok(transport) = McpTransport::parse(&entry.transport) else {
            return rejected(McpRegistryReasonCode::DigestMismatch);
        };
        let artifact_digest = match (transport, entry.artifact, entry.artifact_digest) {
            (McpTransport::Stdio, Some(artifact), Some(artifact_digest)) => {
                let Ok(artifact) = BASE64.decode(artifact) else {
                    return rejected(McpRegistryReasonCode::DigestMismatch);
                };
                if sha256_prefixed(&artifact) != artifact_digest {
                    return rejected(McpRegistryReasonCode::DigestMismatch);
                }
                Some(artifact_digest)
            }
            (McpTransport::Stdio, _, _) => return rejected(McpRegistryReasonCode::DigestMismatch),
            (_, _, artifact_digest) => artifact_digest,
        };
        if entry
            .artifact_reference
            .as_deref()
            .is_some_and(str::is_empty)
        {
            return rejected(McpRegistryReasonCode::DigestMismatch);
        }

        let Ok(candidate) = McpRegistryCandidate::new(McpRegistryCandidateInput {
            registry_id: allowlist.registry_id.clone(),
            server_package_id: entry.server_package_id,
            version: entry.version,
            manifest_digest: entry.manifest_digest.clone(),
            artifact_digest: artifact_digest.clone(),
            publisher_key_id: entry.publisher_key_id.clone(),
            registry_key_id: allowlist.root_key_id.clone(),
            state: McpRegistryCandidateState::Validated,
        }) else {
            return rejected(McpRegistryReasonCode::DigestMismatch);
        };
        evidence.push(McpRegistryVerificationEvidence {
            registry_id: allowlist.registry_id.clone(),
            index_digest: sha256_prefixed(index_bytes),
            root_key_id: allowlist.root_key_id.clone(),
            publisher_key_id: entry.publisher_key_id,
            manifest_digest: entry.manifest_digest,
            artifact_digest,
        });
        candidates.push(candidate);
    }

    McpRegistryVerificationOutcome {
        status: McpRegistryVerificationStatus::Verified,
        reason_code: McpRegistryReasonCode::SignatureInvalid,
        candidates,
        evidence,
    }
}

fn verifying_key(bytes: &[u8]) -> std::result::Result<VerifyingKey, ()> {
    let Ok(bytes) = <[u8; 32]>::try_from(bytes) else {
        return Err(());
    };
    VerifyingKey::from_bytes(&bytes).map_err(|_| ())
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn rejected(reason_code: McpRegistryReasonCode) -> McpRegistryVerificationOutcome {
    McpRegistryVerificationOutcome {
        status: McpRegistryVerificationStatus::Rejected,
        reason_code,
        candidates: vec![],
        evidence: vec![],
    }
}
use zen_agent_ports::{RemoteRegistryRefreshOutcome, RemoteRegistryRefreshStatus};

#[derive(Debug, Deserialize)]
struct RawIndex {
    #[serde(default)]
    entries: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
struct RawEntry {
    entry_id: String,
    kind: String,
    name: String,
    summary: String,
    publisher: String,
    #[serde(default)]
    publisher_url: Option<String>,
    #[serde(default)]
    provenance_url: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    version: String,
    digest_algorithm: String,
    digest: String,
    license: String,
    #[serde(default)]
    capability_declarations: Vec<String>,
    #[serde(default)]
    required_credentials: Vec<String>,
    #[serde(default)]
    required_transports: Vec<String>,
    #[serde(default)]
    declared_tools: Vec<String>,
    #[serde(default)]
    declared_resources: Vec<String>,
    #[serde(default)]
    declared_sandbox_profile: Option<String>,
    #[serde(default)]
    declared_approval_requirement: Option<String>,
    #[serde(default)]
    declared_budget_hint: Option<String>,
    #[serde(default)]
    compatibility: Vec<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NormalizedRemoteRegistryIndex {
    pub index_digest_algorithm: String,
    pub index_digest: String,
    pub entry_count: usize,
    pub blocked_entry_count: usize,
    pub degraded_entry_count: usize,
    pub entries: Vec<RemoteCatalogEntryManifestSnapshot>,
}

pub fn normalize_remote_registry_index(
    source: &RemoteRegistrySourceConfig,
    bytes: &[u8],
) -> Result<NormalizedRemoteRegistryIndex> {
    if bytes.len() as u64 > source.max_index_bytes {
        return Err(anyhow!(RemoteRegistryReasonCode::IndexTooLarge.as_str()));
    }

    let raw: RawIndex = serde_json::from_slice(bytes)
        .map_err(|_| anyhow!(RemoteRegistryReasonCode::IndexInvalid.as_str()))?;
    let entries = raw
        .entries
        .into_iter()
        .map(|entry| normalize_entry(source, entry))
        .collect::<Vec<_>>();
    let blocked_entry_count = entries
        .iter()
        .filter(|entry| entry.state == RemoteCatalogEntryState::Blocked)
        .count();
    let degraded_entry_count = entries
        .iter()
        .filter(|entry| entry.state == RemoteCatalogEntryState::Degraded)
        .count();

    Ok(NormalizedRemoteRegistryIndex {
        index_digest_algorithm: "sha256".to_owned(),
        index_digest: format!("{:x}", Sha256::digest(bytes)),
        entry_count: entries.len(),
        blocked_entry_count,
        degraded_entry_count,
        entries,
    })
}

#[derive(Debug, Clone, Default)]
pub struct FileRemoteRegistryCatalog;

#[async_trait::async_trait]
impl zen_agent_ports::RemoteRegistryCatalogPort for FileRemoteRegistryCatalog {
    async fn refresh_registry_catalog(
        &self,
        request: zen_agent_ports::RemoteRegistryRefreshRequest,
    ) -> Result<RemoteRegistryRefreshOutcome> {
        let source = request.source;
        let bytes = match tokio::fs::read(file_path_from_index_url(&source.index_url)).await {
            Ok(bytes) => bytes,
            Err(error) => {
                return Ok(failed_outcome(
                    source,
                    RemoteRegistryReasonCode::FetchFailed,
                    error.to_string(),
                ));
            }
        };

        match normalize_remote_registry_index(&source, &bytes) {
            Ok(index) => Ok(success_outcome(source, index)),
            Err(error) => {
                let reason = if error
                    .to_string()
                    .contains(RemoteRegistryReasonCode::IndexTooLarge.as_str())
                {
                    RemoteRegistryReasonCode::IndexTooLarge
                } else {
                    RemoteRegistryReasonCode::IndexInvalid
                };
                Ok(failed_outcome(source, reason, error.to_string()))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpRemoteRegistryCatalog {
    client: reqwest::Client,
}

impl Default for HttpRemoteRegistryCatalog {
    fn default() -> Self {
        Self {
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait::async_trait]
impl zen_agent_ports::RemoteRegistryCatalogPort for HttpRemoteRegistryCatalog {
    async fn refresh_registry_catalog(
        &self,
        request: zen_agent_ports::RemoteRegistryRefreshRequest,
    ) -> Result<RemoteRegistryRefreshOutcome> {
        let source = request.source;
        let response = match self
            .client
            .get(&source.index_url)
            .timeout(std::time::Duration::from_secs(source.request_timeout_secs))
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) if error.is_timeout() => {
                return Ok(failed_outcome(
                    source,
                    RemoteRegistryReasonCode::FetchTimeout,
                    "timeout".to_owned(),
                ));
            }
            Err(error) => {
                return Ok(failed_outcome(
                    source,
                    RemoteRegistryReasonCode::FetchFailed,
                    error.to_string(),
                ));
            }
        };

        let bytes = match response.bytes().await {
            Ok(bytes) => bytes,
            Err(error) => {
                return Ok(failed_outcome(
                    source,
                    RemoteRegistryReasonCode::FetchFailed,
                    error.to_string(),
                ));
            }
        };

        match normalize_remote_registry_index(&source, &bytes) {
            Ok(index) => Ok(success_outcome(source, index)),
            Err(error) => {
                let reason = if error
                    .to_string()
                    .contains(RemoteRegistryReasonCode::IndexTooLarge.as_str())
                {
                    RemoteRegistryReasonCode::IndexTooLarge
                } else {
                    RemoteRegistryReasonCode::IndexInvalid
                };
                Ok(failed_outcome(source, reason, error.to_string()))
            }
        }
    }
}

fn success_outcome(
    source: RemoteRegistrySourceConfig,
    index: NormalizedRemoteRegistryIndex,
) -> RemoteRegistryRefreshOutcome {
    RemoteRegistryRefreshOutcome {
        status: RemoteRegistryRefreshStatus::Succeeded,
        evidence: RemoteRegistryRefreshEvidence {
            evidence_id: format!("evidence.{}.{}", source.registry_id, index.index_digest),
            registry_id: source.registry_id,
            transport: source.transport,
            index_url_summary: source.index_url,
            trust_policy_ref: source.trust_policy_ref,
            credential_refs: source.credential_ref.into_iter().collect(),
            network_egress_allowed: source.network_egress_allowed,
            request_timeout_secs: source.request_timeout_secs,
            max_index_bytes: source.max_index_bytes,
            index_digest_algorithm: index.index_digest_algorithm,
            index_digest: index.index_digest,
            entry_count: index.entry_count,
            blocked_entry_count: index.blocked_entry_count,
            degraded_entry_count: index.degraded_entry_count,
            reason_code: RemoteRegistryReasonCode::RefreshSucceeded
                .as_str()
                .to_owned(),
            redaction_marker: "names_only".to_owned(),
            refreshed_at: "2026-05-26T00:00:00Z".to_owned(),
            entries: index.entries,
        },
    }
}

fn failed_outcome(
    source: RemoteRegistrySourceConfig,
    reason: RemoteRegistryReasonCode,
    error_summary: String,
) -> RemoteRegistryRefreshOutcome {
    let safe_summary = sanitize_error_summary(error_summary);
    RemoteRegistryRefreshOutcome {
        status: RemoteRegistryRefreshStatus::Failed,
        evidence: RemoteRegistryRefreshEvidence {
            evidence_id: format!("evidence.{}.failed.{}", source.registry_id, reason.as_str()),
            registry_id: source.registry_id,
            transport: source.transport,
            index_url_summary: source.index_url,
            trust_policy_ref: source.trust_policy_ref,
            credential_refs: source.credential_ref.into_iter().collect(),
            network_egress_allowed: source.network_egress_allowed,
            request_timeout_secs: source.request_timeout_secs,
            max_index_bytes: source.max_index_bytes,
            index_digest_algorithm: "sha256".to_owned(),
            index_digest: safe_summary,
            entry_count: 0,
            blocked_entry_count: 0,
            degraded_entry_count: 0,
            reason_code: reason.as_str().to_owned(),
            redaction_marker: "names_only".to_owned(),
            refreshed_at: "2026-05-26T00:00:00Z".to_owned(),
            entries: vec![],
        },
    }
}

fn file_path_from_index_url(index_url: &str) -> String {
    index_url
        .strip_prefix("file://")
        .unwrap_or(index_url)
        .to_owned()
}

fn sanitize_error_summary(value: String) -> String {
    if looks_secret_like(&value) {
        "[redacted]".to_owned()
    } else {
        bounded(value)
    }
}

fn normalize_entry(
    source: &RemoteRegistrySourceConfig,
    raw: RawEntry,
) -> RemoteCatalogEntryManifestSnapshot {
    let kind = RemoteCatalogEntryKind::parse(raw.kind.as_str())
        .unwrap_or(RemoteCatalogEntryKind::DocumentationOnly);
    let mut state = RemoteCatalogEntryState::ReviewRequired;
    let mut reason_code = RemoteRegistryReasonCode::EntryReviewRequired
        .as_str()
        .to_owned();

    if !source.allowed_entry_kinds.contains(&kind) {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::EntryKindUnsupported
            .as_str()
            .to_owned();
    } else if !source.allowed_publishers.contains(&raw.publisher) {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::EntryPublisherBlocked
            .as_str()
            .to_owned();
    } else if !source.allowed_license_ids.contains(&raw.license) {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::EntryLicenseBlocked
            .as_str()
            .to_owned();
    } else if raw.digest_algorithm != source.required_digest_algorithm
        || raw.digest.len() < 32
        || !raw
            .digest
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::EntryDigestInvalid
            .as_str()
            .to_owned();
    } else if raw
        .required_credentials
        .iter()
        .any(|value| looks_secret_like(value))
    {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::CredentialMissing
            .as_str()
            .to_owned();
    }

    RemoteCatalogEntryManifestSnapshot {
        entry_id: bounded(raw.entry_id),
        kind,
        state,
        name: bounded(raw.name),
        summary: bounded(raw.summary),
        publisher: bounded(raw.publisher),
        publisher_url: raw.publisher_url.map(bounded),
        provenance_url: raw.provenance_url.map(bounded),
        source_url: raw.source_url.map(bounded),
        version: bounded(raw.version),
        digest_algorithm: bounded(raw.digest_algorithm),
        digest: bounded(raw.digest),
        license: bounded(raw.license),
        capability_declarations: raw
            .capability_declarations
            .into_iter()
            .map(bounded)
            .collect(),
        required_credentials: raw
            .required_credentials
            .into_iter()
            .filter(|value| !looks_secret_like(value))
            .map(bounded)
            .collect(),
        required_transports: raw.required_transports.into_iter().map(bounded).collect(),
        declared_tools: raw.declared_tools.into_iter().map(bounded).collect(),
        declared_resources: raw.declared_resources.into_iter().map(bounded).collect(),
        declared_sandbox_profile: raw.declared_sandbox_profile.map(bounded),
        declared_approval_requirement: raw.declared_approval_requirement.map(bounded),
        declared_budget_hint: raw.declared_budget_hint.map(bounded),
        compatibility: raw.compatibility.into_iter().map(bounded).collect(),
        reason_code,
        created_at: raw.created_at.map(bounded),
        updated_at: raw.updated_at.map(bounded),
    }
}

fn bounded(value: String) -> String {
    value.chars().take(512).collect()
}

fn looks_secret_like(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.contains("bearer ")
        || lower.contains("api_key=")
        || lower.contains("apikey=")
        || lower.contains("password=")
        || lower.contains("secret=")
        || lower.contains("token=")
}
