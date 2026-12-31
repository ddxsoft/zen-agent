use super::super::KnowledgeConfigSourceEvidence;
use crate::CredentialDefinition;
use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::IpAddr,
    path::Path,
    sync::Arc,
};
use url::{Host, Url};
use uuid::Uuid;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, ExternalSourceTrustPolicyId,
    KnowledgeBackendId, KnowledgeBackendPolicy, KnowledgeBackendSourceScope,
    KnowledgePromptRetrievalPolicy, KnowledgeReasonCode, KnowledgeReasonMessage,
    KnowledgeStaticValidationError, KnowledgeTitle,
};

/// Validated static authorization. Contains environment variable names, never secret values.
#[derive(Debug, Clone)]
pub struct ValidatedZenKbConfig {
    pub backend_id: KnowledgeBackendId,
    pub display_name: KnowledgeTitle,
    pub endpoint: Url,
    pub expected_instance_id: Uuid,
    pub allowed_addresses: Vec<IpAddr>,
    pub collection_ids: Vec<Uuid>,
    pub credential_ref: CredentialReference,
    pub credential_env: String,
    pub trust_policy_ref: ExternalSourceTrustPolicyId,
    pub policy: KnowledgeBackendPolicy,
    pub allow_network: bool,
    pub allow_local_process: bool,
    pub allow_degraded: bool,
    /// Only true for the personal-edition workbench managed backend.
    /// Static TOML configs always keep this `false` (`EnvReferenceOnly`).
    pub allow_protected_secret: bool,
    /// Only true for the personal-edition workbench managed backend when
    /// `auth_mode` is explicitly `"none"`.
    pub allow_unauthenticated_workbench: bool,
    pub max_query_bytes: usize,
    pub max_top_k: usize,
    pub max_result_count: usize,
    pub max_result_bytes: usize,
    pub source_scope: KnowledgeBackendSourceScope,
}

pub type ZenKbProfileAuthorizations = BTreeMap<KnowledgeBackendId, Arc<ValidatedZenKbConfig>>;

#[derive(Clone, Default)]
pub struct ParsedZenKbConfigs {
    pub profile_authorizations: ZenKbProfileAuthorizations,
    pub effective: BTreeMap<KnowledgeBackendId, Arc<ValidatedZenKbConfig>>,
    pub source_evidence: Vec<KnowledgeConfigSourceEvidence>,
    pub validation_errors: Vec<KnowledgeStaticValidationError>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    backend_id: String,
    display_name: String,
    adapter_kind: String,
    endpoint: String,
    expected_instance_id: Uuid,
    allowed_addresses: Vec<IpAddr>,
    collection_ids: Vec<Uuid>,
    credential_refs: Vec<String>,
    credential_env: String,
    trust_policy_ref: Uuid,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    required: bool,
    #[serde(default = "disabled")]
    prompt_retrieval: String,
    #[serde(default)]
    allow_network: bool,
    #[serde(default)]
    allow_local_process: bool,
    #[serde(default)]
    allow_degraded: bool,
    #[serde(default = "query_limit")]
    max_query_bytes: usize,
    #[serde(default = "count_limit")]
    max_top_k: usize,
    #[serde(default = "count_limit")]
    max_result_count: usize,
    #[serde(default = "bytes_limit")]
    max_result_bytes: usize,
}
fn yes() -> bool {
    true
}
fn disabled() -> String {
    "disabled".into()
}
fn query_limit() -> usize {
    4096
}
fn count_limit() -> usize {
    20
}
fn bytes_limit() -> usize {
    262144
}

/// Normalize a workbench-provided ZenKB endpoint to `http(s)://<host>[:port]/api/v1`.
///
/// Accepts either the base origin (e.g. `http://127.0.0.1:8080` or `http://127.0.0.1:8080/`)
/// or an explicit `/api/v1` suffix. Rejects userinfo, query strings, fragments, backslashes,
/// port 0, non-http(s) schemes, and non-loopback plain HTTP.
pub fn normalize_workbench_zenkb_endpoint(raw: &str) -> Result<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed != raw
        || trimmed.contains(['\\', '?', '#'])
    {
        bail!("knowledge.endpoint_rejected");
    }
    let authority_and_path = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| anyhow!("knowledge.endpoint_rejected"))?;
    let (authority, path) = match authority_and_path.split_once('/') {
        Some((authority, path)) => (authority, path),
        None => (authority_and_path, ""),
    };
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || !matches!(path, "" | "api/v1" | "api/v1/")
    {
        bail!("knowledge.endpoint_rejected");
    }
    let mut url = Url::parse(trimmed).map_err(|_| anyhow!("knowledge.endpoint_rejected"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() == Some(0)
    {
        bail!("knowledge.endpoint_rejected");
    }
    match url
        .host()
        .ok_or_else(|| anyhow!("knowledge.endpoint_rejected"))?
    {
        Host::Ipv4(ip) => {
            let ip = IpAddr::V4(ip);
            if ip.is_unspecified() || ip.is_multicast() {
                bail!("knowledge.endpoint_rejected");
            }
            if url.scheme() == "http" && !ip.is_loopback() {
                bail!("knowledge.endpoint_rejected");
            }
        }
        Host::Ipv6(ip) => {
            let ip = IpAddr::V6(ip);
            if ip.is_unspecified() || ip.is_multicast() {
                bail!("knowledge.endpoint_rejected");
            }
            if url.scheme() == "http" && !ip.is_loopback() {
                bail!("knowledge.endpoint_rejected");
            }
        }
        Host::Domain(host) => {
            if url.scheme() == "http" && host != "localhost" {
                bail!("knowledge.endpoint_rejected");
            }
        }
    }
    url.set_path("/api/v1");
    Ok(url)
}

/// Validate before URL parsing so normalization cannot hide path traversal or userinfo.
/// DNS is deliberately deferred to the transport; this function performs no I/O.
pub fn validate_endpoint(value: &str, allowed: &[IpAddr]) -> Result<Url> {
    if value.trim() != value
        || value.contains(['\\', '?', '#'])
        || allowed.is_empty()
        || allowed
            .iter()
            .any(|ip| ip.is_unspecified() || ip.is_multicast())
    {
        bail!("knowledge.endpoint_rejected");
    }
    let authority_path = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
        .ok_or_else(|| anyhow!("knowledge.endpoint_rejected"))?;
    let (authority, path) = authority_path
        .split_once('/')
        .ok_or_else(|| anyhow!("knowledge.endpoint_rejected"))?;
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || !matches!(path, "api/v1" | "api/v1/")
    {
        bail!("knowledge.endpoint_rejected");
    }
    let mut url = Url::parse(value).map_err(|_| anyhow!("knowledge.endpoint_rejected"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() == Some(0)
    {
        bail!("knowledge.endpoint_rejected");
    }
    match url
        .host()
        .ok_or_else(|| anyhow!("knowledge.endpoint_rejected"))?
    {
        Host::Ipv4(ip) => check_literal(IpAddr::V4(ip), &url, allowed)?,
        Host::Ipv6(ip) => check_literal(IpAddr::V6(ip), &url, allowed)?,
        Host::Domain(host) => {
            if url.scheme() == "http"
                && !(host == "localhost" && allowed.iter().all(IpAddr::is_loopback))
            {
                bail!("knowledge.endpoint_rejected");
            }
        }
    }
    url.set_path("/api/v1");
    Ok(url)
}
fn check_literal(ip: IpAddr, url: &Url, allowed: &[IpAddr]) -> Result<()> {
    if !allowed.contains(&ip) || (url.scheme() == "http" && !ip.is_loopback()) {
        bail!("knowledge.endpoint_rejected");
    }
    Ok(())
}

fn validate(raw: RawConfig, scope: KnowledgeBackendSourceScope) -> Result<ValidatedZenKbConfig> {
    if raw.adapter_kind != "zenkb_http"
        || !raw.allow_network
        || raw.allow_local_process
        || raw.credential_refs.len() != 1
        || raw.collection_ids.is_empty()
        || raw.collection_ids.len() > 200
        || raw.expected_instance_id.is_nil()
        || raw.trust_policy_ref.is_nil()
        || raw.collection_ids.iter().any(Uuid::is_nil)
        || raw.collection_ids.iter().collect::<BTreeSet<_>>().len() != raw.collection_ids.len()
        || raw.allowed_addresses.iter().collect::<BTreeSet<_>>().len()
            != raw.allowed_addresses.len()
        || !valid_env_name(&raw.credential_env)
        || !(1..=4096).contains(&raw.max_query_bytes)
        || !(1..=20).contains(&raw.max_top_k)
        || !(1..=20).contains(&raw.max_result_count)
        || !(1..=262144).contains(&raw.max_result_bytes)
    {
        bail!("knowledge.invalid_zenkb_config");
    }
    let prompt_retrieval = match raw.prompt_retrieval.as_str() {
        "disabled" => KnowledgePromptRetrievalPolicy::Disabled,
        "automatic" => KnowledgePromptRetrievalPolicy::Automatic,
        _ => bail!("knowledge.invalid_zenkb_config"),
    };
    Ok(ValidatedZenKbConfig {
        backend_id: KnowledgeBackendId::new(raw.backend_id)?,
        display_name: KnowledgeTitle::new(raw.display_name)?,
        endpoint: validate_endpoint(&raw.endpoint, &raw.allowed_addresses)?,
        expected_instance_id: raw.expected_instance_id,
        allowed_addresses: raw.allowed_addresses,
        collection_ids: raw.collection_ids,
        credential_ref: CredentialReference::new(
            raw.credential_refs
                .into_iter()
                .next()
                .expect("one reference"),
        )?,
        credential_env: raw.credential_env,
        trust_policy_ref: ExternalSourceTrustPolicyId(raw.trust_policy_ref),
        policy: KnowledgeBackendPolicy {
            enabled: raw.enabled,
            required: raw.required,
            prompt_retrieval,
        },
        allow_network: true,
        allow_local_process: false,
        allow_degraded: raw.allow_degraded,
        allow_protected_secret: false,
        allow_unauthenticated_workbench: false,
        max_query_bytes: raw.max_query_bytes,
        max_top_k: raw.max_top_k,
        max_result_count: raw.max_result_count,
        max_result_bytes: raw.max_result_bytes,
        source_scope: scope,
    })
}
fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 128
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

struct Entry {
    id: Option<KnowledgeBackendId>,
    relevant: bool,
    config: Option<Arc<ValidatedZenKbConfig>>,
    evidence: KnowledgeConfigSourceEvidence,
    invalid: bool,
}
impl Entry {
    fn reject(&mut self) {
        self.relevant = true;
        self.invalid = true;
        self.config = None;
        self.evidence.state = "invalid".into();
        self.evidence.final_source = false;
        self.evidence.reason_code = KnowledgeReasonCode::BackendInvalidConfig;
    }
}

fn load_scope(
    directory: &Path,
    scope: KnowledgeBackendSourceScope,
    prefix: &str,
) -> Result<(Vec<Entry>, bool)> {
    if !directory.exists() {
        return Ok((Vec::new(), false));
    }
    let mut paths = fs::read_dir(directory)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.retain(|p| {
        p.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("toml"))
    });
    paths.sort();
    let mut entries = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path).ok();
        let value = text
            .as_deref()
            .and_then(|s| toml::from_str::<toml::Value>(s).ok());
        let get = |key: &str| value.as_ref().and_then(|v| v.get(key));
        let id = get("backend_id")
            .and_then(toml::Value::as_str)
            .and_then(|s| KnowledgeBackendId::new(s).ok());
        let kind = get("adapter_kind").and_then(toml::Value::as_str);
        let relevant = kind == Some("zenkb_http") || value.is_none();
        let config = if kind == Some("zenkb_http") {
            text.as_deref()
                .and_then(|s| toml::from_str::<RawConfig>(s).ok())
                .and_then(|raw| validate(raw, scope).ok())
                .map(Arc::new)
        } else {
            None
        };
        let enabled = get("enabled")
            .and_then(toml::Value::as_bool)
            .or_else(|| config.as_ref().map(|c| c.policy.enabled));
        let required = get("required")
            .and_then(toml::Value::as_bool)
            .or_else(|| config.as_ref().map(|c| c.policy.required));
        let prompt_retrieval = config
            .as_ref()
            .map(|c| c.policy.prompt_retrieval)
            .or_else(
                || match get("prompt_retrieval").and_then(toml::Value::as_str) {
                    Some("automatic") => Some(KnowledgePromptRetrievalPolicy::Automatic),
                    Some("disabled") => Some(KnowledgePromptRetrievalPolicy::Disabled),
                    _ => None,
                },
            );
        let invalid = relevant && config.is_none();
        entries.push(Entry {
            id: id.clone(),
            relevant,
            config,
            invalid,
            evidence: KnowledgeConfigSourceEvidence {
                backend_id: id,
                source_scope: scope,
                source_label: format!(
                    "{prefix}/{}",
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("invalid.toml")
                ),
                state: if invalid { "invalid" } else { "valid" }.into(),
                final_source: false,
                shadowed_sources: Vec::new(),
                enabled,
                required,
                prompt_retrieval,
                reason_code: if invalid {
                    KnowledgeReasonCode::BackendInvalidConfig
                } else {
                    KnowledgeReasonCode::BackendCheckReady
                },
            },
        });
    }
    // Count every adapter kind, including malformed entries with a readable ID.
    let mut ids = BTreeMap::<KnowledgeBackendId, Vec<usize>>::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some(id) = &e.id {
            ids.entry(id.clone()).or_default().push(i);
        }
    }
    let duplicates = ids
        .values()
        .filter(|indexes| indexes.len() > 1 && indexes.iter().any(|i| entries[*i].relevant))
        .cloned()
        .collect::<Vec<_>>();
    for indexes in duplicates {
        for i in indexes {
            entries[i].reject();
        }
    }
    let mut refs = BTreeMap::<String, Vec<usize>>::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some(cfg) = &e.config {
            refs.entry(cfg.credential_ref.as_str().into())
                .or_default()
                .push(i);
        }
    }
    let mut credential_conflict = false;
    for indexes in refs.values().filter(|v| v.len() > 1) {
        credential_conflict = true;
        for i in indexes {
            entries[*i].reject();
        }
    }
    Ok((entries, credential_conflict))
}

fn is_narrower(candidate: &ValidatedZenKbConfig, anchor: &ValidatedZenKbConfig) -> bool {
    candidate.endpoint == anchor.endpoint
        && candidate.expected_instance_id == anchor.expected_instance_id
        && candidate.display_name == anchor.display_name
        && candidate.credential_ref == anchor.credential_ref
        && candidate.credential_env == anchor.credential_env
        && candidate.trust_policy_ref == anchor.trust_policy_ref
        && candidate.allowed_addresses.iter().collect::<BTreeSet<_>>()
            == anchor.allowed_addresses.iter().collect::<BTreeSet<_>>()
        && candidate.allow_degraded == anchor.allow_degraded
        && candidate
            .collection_ids
            .iter()
            .all(|id| anchor.collection_ids.contains(id))
        && candidate.max_query_bytes <= anchor.max_query_bytes
        && candidate.max_top_k <= anchor.max_top_k
        && candidate.max_result_count <= anchor.max_result_count
        && candidate.max_result_bytes <= anchor.max_result_bytes
}

/// Parse static configuration only. No DNS, environment lookup, credential resolution or HTTP.
pub fn parse_zenkb_configs(
    profile_dir: &Path,
    workspace_root: &Path,
) -> Result<ParsedZenKbConfigs> {
    let workspace = fs::canonicalize(workspace_root)
        .map_err(|_| anyhow!("knowledge workspace root is unavailable"))?;
    if !workspace.is_dir() {
        bail!("knowledge workspace root is not a directory");
    }
    let profile_dir = profile_dir.join("knowledge");
    let workspace_dir = workspace.join(".zen-agent/knowledge");
    let same = profile_dir.exists()
        && workspace_dir.exists()
        && fs::canonicalize(&profile_dir)? == fs::canonicalize(&workspace_dir)?;
    let (mut profile, _) = load_scope(
        &profile_dir,
        KnowledgeBackendSourceScope::Profile,
        "profile/knowledge",
    )?;
    let (mut workspace, _) = if same {
        (Vec::new(), false)
    } else {
        load_scope(
            &workspace_dir,
            KnowledgeBackendSourceScope::Workspace,
            ".zen-agent/knowledge",
        )?
    };
    let mut parsed = ParsedZenKbConfigs::default();
    for entry in &mut profile {
        if let Some(cfg) = &entry.config {
            parsed
                .profile_authorizations
                .insert(cfg.backend_id.clone(), cfg.clone());
            parsed.effective.insert(cfg.backend_id.clone(), cfg.clone());
            entry.evidence.final_source = true;
        }
    }
    for entry in &mut workspace {
        let anchor = entry
            .id
            .as_ref()
            .and_then(|id| parsed.profile_authorizations.get(id));
        if !entry.relevant && anchor.is_none() {
            continue;
        }
        if let Some(id) = &entry.id {
            parsed.effective.remove(id);
        }
        let valid = entry
            .config
            .as_ref()
            .zip(anchor)
            .is_some_and(|(candidate, anchor)| is_narrower(candidate, anchor));
        if valid {
            let cfg = entry.config.as_ref().expect("valid candidate");
            parsed.effective.insert(cfg.backend_id.clone(), cfg.clone());
            entry.evidence.final_source = true;
            if let Some(old) = profile
                .iter_mut()
                .find(|e| e.id == entry.id && e.config.is_some())
            {
                entry
                    .evidence
                    .shadowed_sources
                    .push(old.evidence.source_label.clone());
            }
        } else {
            entry.reject();
        }
        for old in profile
            .iter_mut()
            .filter(|e| e.id.is_some() && e.id == entry.id)
        {
            old.evidence.final_source = false;
            if !old.invalid {
                old.evidence.state = "shadowed".into();
            }
        }
    }
    for entry in profile.into_iter().chain(workspace).filter(|e| e.relevant) {
        if entry.invalid {
            parsed
                .validation_errors
                .push(KnowledgeStaticValidationError {
                    backend_id: entry.id,
                    reason_code: KnowledgeReasonCode::BackendInvalidConfig,
                    message: KnowledgeReasonMessage::new(format!(
                        "knowledge backend configuration rejected: {}",
                        entry.evidence.source_label
                    ))?,
                });
        }
        parsed.source_evidence.push(entry.evidence);
    }
    Ok(parsed)
}

/// Discover profile-authorized references. This does not read their environment values.
pub fn load_knowledge_credential_definitions(
    profile_dir: &Path,
) -> Result<Vec<CredentialDefinition>> {
    let (entries, conflict) = load_scope(
        &profile_dir.join("knowledge"),
        KnowledgeBackendSourceScope::Profile,
        "profile/knowledge",
    )?;
    if conflict {
        bail!("knowledge.credential_reference_conflict");
    }
    Ok(entries
        .into_iter()
        .filter_map(|e| e.config)
        .filter(|c| c.policy.enabled)
        .map(|cfg| {
            CredentialDefinition::env(
                cfg.credential_ref.clone(),
                CredentialScope::Knowledge,
                CredentialKind::BearerToken,
                cfg.credential_env.clone(),
            )
        })
        .collect())
}

#[cfg(test)]
mod workbench_endpoint_tests {
    use super::normalize_workbench_zenkb_endpoint;

    #[test]
    fn normalize_workbench_zenkb_endpoint_accepts_valid_and_rejects_unsafe() {
        assert_eq!(
            normalize_workbench_zenkb_endpoint("http://127.0.0.1:8080")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8080/api/v1"
        );
        assert_eq!(
            normalize_workbench_zenkb_endpoint("http://localhost:8080/api/v1/")
                .unwrap()
                .as_str(),
            "http://localhost:8080/api/v1"
        );
        assert_eq!(
            normalize_workbench_zenkb_endpoint("http://[::1]:9000/")
                .unwrap()
                .as_str(),
            "http://[::1]:9000/api/v1"
        );
        assert_eq!(
            normalize_workbench_zenkb_endpoint("https://kb.example.com")
                .unwrap()
                .as_str(),
            "https://kb.example.com/api/v1"
        );
        for rejected in [
            "",
            " http://127.0.0.1:8080",
            "http://example.com:8080",
            "https://user:pass@kb.example.com",
            "https://kb.example.com?token=secret",
            "https://kb.example.com#frag",
            "https://kb.example.com/other/path",
            "ftp://kb.example.com",
            "http://0.0.0.0:8080",
        ] {
            assert!(
                normalize_workbench_zenkb_endpoint(rejected).is_err(),
                "expected rejection for {rejected:?}"
            );
        }
    }
}
