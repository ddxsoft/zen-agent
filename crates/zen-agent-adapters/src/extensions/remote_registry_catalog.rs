use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    RemoteCatalogEntryKind, RemoteCatalogEntryManifestSnapshot, RemoteCatalogEntryState,
    RemoteRegistryReasonCode, RemoteRegistrySourceConfig,
};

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
        || !raw.digest.chars().all(|character| character.is_ascii_hexdigit())
    {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::EntryDigestInvalid
            .as_str()
            .to_owned();
    } else if raw.required_credentials.iter().any(|value| looks_secret_like(value)) {
        state = RemoteCatalogEntryState::Blocked;
        reason_code = RemoteRegistryReasonCode::CredentialMissing.as_str().to_owned();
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
        capability_declarations: raw.capability_declarations.into_iter().map(bounded).collect(),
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
