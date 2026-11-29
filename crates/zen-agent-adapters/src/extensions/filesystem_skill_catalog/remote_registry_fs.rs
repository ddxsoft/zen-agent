use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct RemoteRegistrySourceFile {
    registry_id: String,
    display_name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    transport: String,
    index_url: String,
    trust_policy_ref: Option<String>,
    credential_ref: Option<String>,
    #[serde(default)]
    allowed_publishers: Vec<String>,
    #[serde(default)]
    allowed_entry_kinds: Vec<String>,
    #[serde(default)]
    allowed_licenses: Vec<String>,
    #[serde(default = "default_digest_algorithm")]
    required_digest_algorithm: String,
    #[serde(default = "default_max_index_bytes")]
    max_index_bytes: u64,
    #[serde(default = "default_max_entries")]
    #[allow(dead_code)]
    max_entries: u64,
    #[serde(default = "default_request_timeout_secs")]
    request_timeout_secs: u64,
    #[serde(default = "default_cache_ttl_secs")]
    cache_ttl_secs: u64,
    #[serde(default = "default_true")]
    require_https: bool,
    #[serde(default = "default_true")]
    #[allow(dead_code)]
    review_required: bool,
    #[serde(default)]
    network_egress_allowed: Option<bool>,
    #[serde(default)]
    allow_localhost: Option<bool>,
}

pub(super) fn default_true() -> bool {
    true
}

pub(super) fn default_digest_algorithm() -> String {
    "sha256".to_owned()
}

pub(super) fn default_max_index_bytes() -> u64 {
    512 * 1024
}

pub(super) fn default_max_entries() -> u64 {
    100
}

pub(super) fn default_request_timeout_secs() -> u64 {
    10
}

pub(super) fn default_cache_ttl_secs() -> u64 {
    3600
}

impl FilesystemSkillCatalog {
    pub(super) fn remote_registry_sources_dir(&self) -> Option<PathBuf> {
        self.profile_skills_dir
            .parent()
            .map(|profile_dir| profile_dir.join("remote-registries"))
    }

    pub(super) fn filesystem_remote_registry_sources(
        &self,
    ) -> Result<Vec<RemoteRegistrySourceConfig>> {
        let Some(dir) = self.remote_registry_sources_dir() else {
            return Ok(Vec::new());
        };
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut sources = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let raw = std::fs::read_to_string(&path)?;
            let source: RemoteRegistrySourceFile = serde_json::from_str(&raw)?;
            let allowed_entry_kinds = source
                .allowed_entry_kinds
                .iter()
                .map(|kind| RemoteCatalogEntryKind::parse(kind))
                .collect::<Result<Vec<_>>>()?;
            let transport = RemoteRegistryTransport::parse(&source.transport)?;
            let network_egress_allowed = source
                .network_egress_allowed
                .unwrap_or(matches!(transport, RemoteRegistryTransport::Http));
            let allow_localhost = source.allow_localhost.unwrap_or(!source.require_https);
            sources.push(RemoteRegistrySourceConfig::from_spec(
                zen_agent_domain::RemoteRegistrySourceSpec {
                    registry_id: source.registry_id,
                    display_name: source.display_name,
                    enabled: source.enabled,
                    transport,
                    index_url: source.index_url,
                    trust_policy_ref: source.trust_policy_ref,
                    credential_ref: source.credential_ref,
                    allowed_publishers: source.allowed_publishers,
                    allowed_entry_kinds,
                    allowed_license_ids: source.allowed_licenses,
                    required_digest_algorithm: source.required_digest_algorithm,
                    max_index_bytes: source.max_index_bytes,
                    request_timeout_secs: source.request_timeout_secs,
                    cache_ttl_secs: source.cache_ttl_secs,
                    network_egress_allowed,
                    allow_localhost,
                },
            )?);
        }
        Ok(sources)
    }
}
