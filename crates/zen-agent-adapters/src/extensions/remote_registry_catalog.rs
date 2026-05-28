use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    RemoteCatalogEntryKind, RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState,
    RemoteRegistryReasonCode, RemoteRegistryRefreshEvidence, RemoteRegistrySourceConfig,
};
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
