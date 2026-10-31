use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::zenkb::{
    parse_zenkb_configs, ParsedZenKbConfigs, ZenKbKnowledgeBackendChecker, ZenKbKnowledgeRetriever,
    ZenKbProfileAuthorizations,
};
use anyhow::{anyhow, Result};
use serde::Deserialize;
use uuid::Uuid;
use zen_agent_domain::{
    CredentialReference, ExternalSourceTrustPolicyId, KnowledgeAdapterKind,
    KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities, KnowledgeBackendDescriptor,
    KnowledgeBackendId, KnowledgeBackendLocation, KnowledgeBackendPolicy,
    KnowledgeBackendSourceScope, KnowledgePromptRetrievalPolicy, KnowledgeReasonCode,
    KnowledgeReasonMessage, KnowledgeStaticValidationError, KnowledgeTitle,
};
use zen_agent_ports::{
    CredentialPoolPort, ExternalSourceTrustPolicyStorePort, KnowledgeBackendCheckPort,
};

use super::{
    filesystem::{
        filesystem_knowledge_capabilities, FilesystemKnowledgeBackendChecker,
        FilesystemKnowledgeRetriever,
    },
    registry::{
        KnowledgeBackendCheckRegistration, KnowledgeBackendRegistration,
        StaticKnowledgeBackendChecker,
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeConfigSourceEvidence {
    pub backend_id: Option<KnowledgeBackendId>,
    pub source_scope: KnowledgeBackendSourceScope,
    pub source_label: String,
    pub state: String,
    pub final_source: bool,
    pub shadowed_sources: Vec<String>,
    pub enabled: Option<bool>,
    pub required: Option<bool>,
    pub prompt_retrieval: Option<KnowledgePromptRetrievalPolicy>,
    pub reason_code: KnowledgeReasonCode,
}

#[derive(Clone)]
pub struct KnowledgeConfigLoadReport {
    pub zenkb_authorizations: ZenKbProfileAuthorizations,
    pub registrations: Vec<KnowledgeBackendRegistration>,
    pub checker: Arc<dyn KnowledgeBackendCheckPort>,
    pub source_evidence: Vec<KnowledgeConfigSourceEvidence>,
    pub validation_errors: Vec<KnowledgeStaticValidationError>,
    pub allowed_backend_ids: Vec<KnowledgeBackendId>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKnowledgeBackendConfig {
    backend_id: String,
    display_name: String,
    adapter_kind: String,
    root: PathBuf,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    required: bool,
    #[serde(default = "default_prompt_retrieval")]
    prompt_retrieval: String,
    #[serde(default)]
    credential_refs: Vec<String>,
    #[serde(default)]
    trust_policy_ref: Option<String>,
    #[serde(default)]
    allow_network: bool,
    #[serde(default)]
    allow_local_process: bool,
    #[serde(default = "default_max_query_bytes")]
    max_query_bytes: usize,
    #[serde(default = "default_max_top_k")]
    max_top_k: usize,
    #[serde(default = "default_max_result_count")]
    max_result_count: usize,
    #[serde(default = "default_max_result_bytes")]
    max_result_bytes: usize,
}

struct ConfigAttempt {
    evidence: KnowledgeConfigSourceEvidence,
    registration: Option<KnowledgeBackendRegistration>,
    check_registration: Option<KnowledgeBackendCheckRegistration>,
    validation_error: Option<KnowledgeStaticValidationError>,
}

pub fn load_knowledge_backend_configs(
    profile_dir: &Path,
    workspace_root: &Path,
) -> Result<KnowledgeConfigLoadReport> {
    load_configs(profile_dir, workspace_root, None)
}
pub fn load_knowledge_backend_configs_with_dependencies(
    profile_dir: &Path,
    workspace_root: &Path,
    credentials: Arc<dyn CredentialPoolPort>,
    trust: Arc<dyn ExternalSourceTrustPolicyStorePort>,
) -> Result<KnowledgeConfigLoadReport> {
    load_configs(profile_dir, workspace_root, Some((credentials, trust)))
}
type Dependencies = (
    Arc<dyn CredentialPoolPort>,
    Arc<dyn ExternalSourceTrustPolicyStorePort>,
);
struct HttpContext {
    parsed: ParsedZenKbConfigs,
    dependencies: Option<Dependencies>,
    same_config_directory: bool,
}
fn load_configs(
    profile_dir: &Path,
    workspace_root: &Path,
    dependencies: Option<Dependencies>,
) -> Result<KnowledgeConfigLoadReport> {
    let mut http = HttpContext {
        parsed: parse_zenkb_configs(profile_dir, workspace_root)?,
        dependencies,
        same_config_directory: false,
    };
    let workspace_root = fs::canonicalize(workspace_root)
        .map_err(|_| anyhow!("knowledge workspace root is unavailable"))?;
    if !workspace_root.is_dir() {
        return Err(anyhow!("knowledge workspace root is not a directory"));
    }
    let profile_knowledge_dir = profile_dir.join("knowledge");
    let workspace_knowledge_dir = workspace_root.join(".zen-agent").join("knowledge");
    let same_config_directory = profile_knowledge_dir.exists()
        && workspace_knowledge_dir.exists()
        && fs::canonicalize(&profile_knowledge_dir)? == fs::canonicalize(&workspace_knowledge_dir)?;
    http.same_config_directory = same_config_directory;
    let mut attempts = if same_config_directory {
        Vec::new()
    } else {
        load_scope(
            &profile_knowledge_dir,
            KnowledgeBackendSourceScope::Profile,
            "profile/knowledge",
            &workspace_root,
            &http,
        )?
    };
    let profile_len = attempts.len();
    attempts.extend(load_scope(
        &workspace_knowledge_dir,
        KnowledgeBackendSourceScope::Workspace,
        ".zen-agent/knowledge",
        &workspace_root,
        &http,
    )?);

    invalidate_same_scope_duplicates(&mut attempts[..profile_len]);
    invalidate_same_scope_duplicates(&mut attempts[profile_len..]);

    let mut selected = BTreeMap::<KnowledgeBackendId, usize>::new();
    for (index, attempt) in attempts[..profile_len].iter().enumerate() {
        if attempt.registration.is_some() {
            if let Some(backend_id) = attempt.evidence.backend_id.clone() {
                selected.insert(backend_id, index);
            }
        }
    }
    let profile_selected = selected.clone();
    for (offset, attempt) in attempts[profile_len..].iter().enumerate() {
        let index = profile_len + offset;
        if let Some(backend_id) = attempt.evidence.backend_id.clone() {
            selected.remove(&backend_id);
            if attempt.registration.is_some() {
                selected.insert(backend_id, index);
            }
        }
    }

    for (backend_id, index) in &selected {
        let shadowed_sources = profile_selected
            .get(backend_id)
            .filter(|profile_index| **profile_index != *index)
            .map(|profile_index| vec![attempts[*profile_index].evidence.source_label.clone()])
            .unwrap_or_default();
        attempts[*index].evidence.final_source = true;
        attempts[*index].evidence.state = "valid".to_owned();
        attempts[*index].evidence.shadowed_sources = shadowed_sources;
    }
    for (backend_id, profile_index) in profile_selected {
        if selected
            .get(&backend_id)
            .is_none_or(|index| *index != profile_index)
        {
            attempts[profile_index].evidence.state = "shadowed".to_owned();
        }
    }

    let mut registrations = Vec::with_capacity(selected.len());
    let mut check_registrations = Vec::with_capacity(selected.len());
    for index in selected.values() {
        if let Some(registration) = attempts[*index].registration.clone() {
            registrations.push(registration);
        }
        if let Some(registration) = attempts[*index].check_registration.clone() {
            check_registrations.push(registration);
        }
    }
    registrations
        .sort_by(|left, right| left.descriptor.backend_id.cmp(&right.descriptor.backend_id));
    check_registrations.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
    let allowed_backend_ids = registrations
        .iter()
        .map(|registration| registration.descriptor.backend_id.clone())
        .collect::<Vec<_>>();
    let validation_errors = attempts
        .iter()
        .filter_map(|attempt| attempt.validation_error.clone())
        .collect();
    let source_evidence = attempts
        .into_iter()
        .map(|attempt| attempt.evidence)
        .collect();

    Ok(KnowledgeConfigLoadReport {
        zenkb_authorizations: http.parsed.profile_authorizations,
        registrations,
        checker: Arc::new(StaticKnowledgeBackendChecker::new(check_registrations)),
        source_evidence,
        validation_errors,
        allowed_backend_ids,
    })
}

fn load_scope(
    directory: &Path,
    source_scope: KnowledgeBackendSourceScope,
    source_prefix: &str,
    workspace_root: &Path,
    http: &HttpContext,
) -> Result<Vec<ConfigAttempt>> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut paths = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
        })
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|path| {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("invalid.toml");
            let source_label = format!("{source_prefix}/{file_name}");
            match fs::read_to_string(&path) {
                Ok(contents) => {
                    parse_attempt(&contents, source_scope, source_label, workspace_root, http)
                }
                Err(_) => invalid_attempt(None, source_scope, source_label, None, None, None),
            }
        })
        .collect())
}

fn parse_attempt(
    contents: &str,
    source_scope: KnowledgeBackendSourceScope,
    source_label: String,
    workspace_root: &Path,
    http: &HttpContext,
) -> ConfigAttempt {
    let raw_value = toml::from_str::<toml::Value>(contents).ok();
    let backend_id = raw_value
        .as_ref()
        .and_then(|value| value.get("backend_id"))
        .and_then(toml::Value::as_str)
        .and_then(|value| KnowledgeBackendId::new(value).ok());
    let enabled = raw_value
        .as_ref()
        .and_then(|value| value.get("enabled"))
        .and_then(toml::Value::as_bool);
    let required = raw_value
        .as_ref()
        .and_then(|value| value.get("required"))
        .and_then(toml::Value::as_bool);
    let prompt_retrieval = raw_value
        .as_ref()
        .and_then(|value| value.get("prompt_retrieval"))
        .and_then(toml::Value::as_str)
        .and_then(parse_prompt_retrieval);
    let is_http = raw_value
        .as_ref()
        .and_then(|v| v.get("adapter_kind"))
        .and_then(toml::Value::as_str)
        == Some("zenkb_http");
    if is_http {
        let source_label = if http.same_config_directory {
            source_label.replacen(".zen-agent/knowledge/", "profile/knowledge/", 1)
        } else {
            source_label
        };
        let source_scope = if http.same_config_directory {
            KnowledgeBackendSourceScope::Profile
        } else {
            source_scope
        };
        let mut attempt = invalid_attempt(
            backend_id.clone(),
            source_scope,
            source_label.clone(),
            enabled,
            required,
            prompt_retrieval,
        );
        let Some(id) = backend_id else { return attempt };
        let evidence = http
            .parsed
            .source_evidence
            .iter()
            .find(|e| e.source_label == source_label);
        if let Some(e) = evidence {
            attempt.evidence = e.clone();
            if e.state == "shadowed" {
                attempt.validation_error = None;
            }
        }
        let Some(cfg) = http
            .parsed
            .effective
            .get(&id)
            .filter(|_| evidence.is_some_and(|e| e.final_source))
        else {
            return attempt;
        };
        let Some((credentials, trust)) = &http.dependencies else {
            attempt.evidence.reason_code = KnowledgeReasonCode::BackendCredentialMissing;
            if let Some(e) = &mut attempt.validation_error {
                e.reason_code = KnowledgeReasonCode::BackendCredentialMissing;
            }
            return attempt;
        };
        let descriptor =
            zen_agent_domain::KnowledgeUri::new(cfg.endpoint.to_string()).and_then(|endpoint| {
                KnowledgeBackendDescriptor::new(
                    id.clone(),
                    cfg.display_name.clone(),
                    KnowledgeAdapterKind::new("zenkb_http").expect("static adapter kind"),
                    cfg.policy.clone(),
                    KnowledgeBackendLocation::Endpoint(endpoint),
                    cfg.source_scope,
                    vec![cfg.credential_ref.clone()],
                    Some(cfg.trust_policy_ref.clone()),
                    KnowledgeBackendAccessPolicy {
                        allow_network: true,
                        allow_local_process: false,
                    },
                    KnowledgeBackendCapabilities::new(
                        true,
                        true,
                        true,
                        false,
                        true,
                        false,
                        true,
                        cfg.max_query_bytes,
                        cfg.max_top_k,
                        cfg.max_result_count,
                        cfg.max_result_bytes,
                    )
                    .expect("validated limits"),
                )
            });
        let built = (|| -> Result<_> {
            Ok((
                descriptor?,
                ZenKbKnowledgeRetriever::new(
                    cfg.clone(),
                    workspace_root.to_path_buf(),
                    credentials.clone(),
                    trust.clone(),
                )?,
                ZenKbKnowledgeBackendChecker::new(
                    cfg.clone(),
                    workspace_root.to_path_buf(),
                    credentials.clone(),
                    trust.clone(),
                )?,
            ))
        })();
        if let Ok((descriptor, retriever, checker)) = built {
            attempt.registration = Some(KnowledgeBackendRegistration {
                descriptor,
                retriever: Arc::new(retriever),
            });
            attempt.check_registration = Some(KnowledgeBackendCheckRegistration {
                backend_id: id,
                checker: Arc::new(checker),
            });
            attempt.validation_error = None;
        }
        return attempt;
    }
    // A workspace file cannot change a profile HTTP authorization into a filesystem backend.
    if source_scope == KnowledgeBackendSourceScope::Workspace
        && backend_id
            .as_ref()
            .is_some_and(|id| http.parsed.profile_authorizations.contains_key(id))
    {
        return invalid_attempt(
            backend_id,
            source_scope,
            source_label,
            enabled,
            required,
            prompt_retrieval,
        );
    }
    let raw = match toml::from_str::<RawKnowledgeBackendConfig>(contents) {
        Ok(raw) => raw,
        Err(_) => {
            return invalid_attempt(
                backend_id,
                source_scope,
                source_label,
                enabled,
                required,
                prompt_retrieval,
            )
        }
    };
    match build_attempt(raw, source_scope, source_label.clone(), workspace_root) {
        Ok(attempt) => attempt,
        Err(_) => invalid_attempt(
            backend_id,
            source_scope,
            source_label,
            enabled,
            required,
            prompt_retrieval,
        ),
    }
}

fn build_attempt(
    raw: RawKnowledgeBackendConfig,
    source_scope: KnowledgeBackendSourceScope,
    source_label: String,
    workspace_root: &Path,
) -> Result<ConfigAttempt> {
    if raw.adapter_kind != "filesystem"
        || raw.allow_network
        || raw.allow_local_process
        || !raw.credential_refs.is_empty()
    {
        return Err(anyhow!("unsupported knowledge backend configuration"));
    }
    let backend_id = KnowledgeBackendId::new(raw.backend_id)?;
    let prompt_retrieval = parse_prompt_retrieval(&raw.prompt_retrieval)
        .ok_or_else(|| anyhow!("unsupported prompt retrieval mode"))?;
    let configured_root = if raw.root.is_absolute() {
        raw.root
    } else {
        workspace_root.join(raw.root)
    };
    let configured_root = fs::canonicalize(configured_root)?;
    if !configured_root.is_dir() || !configured_root.starts_with(workspace_root) {
        return Err(anyhow!("knowledge filesystem root escapes workspace"));
    }
    let maximum = filesystem_knowledge_capabilities();
    let capabilities = KnowledgeBackendCapabilities::new(
        true,
        false,
        false,
        false,
        true,
        true,
        true,
        raw.max_query_bytes,
        raw.max_top_k,
        raw.max_result_count,
        raw.max_result_bytes,
    )?;
    if capabilities.max_query_bytes > maximum.max_query_bytes
        || capabilities.max_top_k > maximum.max_top_k
        || capabilities.max_result_count > maximum.max_result_count
        || capabilities.max_result_bytes > maximum.max_result_bytes
    {
        return Err(anyhow!("knowledge filesystem limits exceed adapter bounds"));
    }
    let trust_policy_id = raw
        .trust_policy_ref
        .map(|value| Uuid::parse_str(&value).map(ExternalSourceTrustPolicyId))
        .transpose()?;
    let descriptor = KnowledgeBackendDescriptor::new(
        backend_id.clone(),
        KnowledgeTitle::new(raw.display_name)?,
        KnowledgeAdapterKind::new(raw.adapter_kind)?,
        KnowledgeBackendPolicy {
            enabled: raw.enabled,
            required: raw.required,
            prompt_retrieval,
        },
        KnowledgeBackendLocation::FilesystemRoot(configured_root),
        source_scope,
        Vec::<CredentialReference>::new(),
        trust_policy_id,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        capabilities,
    )?;
    let retriever =
        FilesystemKnowledgeRetriever::new(descriptor.clone(), workspace_root.to_path_buf())?;
    let checker =
        FilesystemKnowledgeBackendChecker::new(descriptor.clone(), workspace_root.to_path_buf())?;
    Ok(ConfigAttempt {
        evidence: KnowledgeConfigSourceEvidence {
            backend_id: Some(backend_id.clone()),
            source_scope,
            source_label,
            state: "valid".to_owned(),
            final_source: false,
            shadowed_sources: Vec::new(),
            enabled: Some(raw.enabled),
            required: Some(raw.required),
            prompt_retrieval: Some(prompt_retrieval),
            reason_code: KnowledgeReasonCode::BackendCheckReady,
        },
        registration: Some(KnowledgeBackendRegistration {
            descriptor,
            retriever: Arc::new(retriever),
        }),
        check_registration: Some(KnowledgeBackendCheckRegistration {
            backend_id,
            checker: Arc::new(checker),
        }),
        validation_error: None,
    })
}

fn invalidate_same_scope_duplicates(attempts: &mut [ConfigAttempt]) {
    let mut counts = BTreeMap::<KnowledgeBackendId, usize>::new();
    for attempt in attempts.iter() {
        if let Some(backend_id) = &attempt.evidence.backend_id {
            *counts.entry(backend_id.clone()).or_default() += 1;
        }
    }
    let duplicates = counts
        .into_iter()
        .filter_map(|(backend_id, count)| (count > 1).then_some(backend_id))
        .collect::<BTreeSet<_>>();
    for attempt in attempts {
        if attempt
            .evidence
            .backend_id
            .as_ref()
            .is_some_and(|backend_id| duplicates.contains(backend_id))
        {
            attempt.registration = None;
            attempt.check_registration = None;
            attempt.evidence.state = "invalid".to_owned();
            attempt.evidence.final_source = false;
            attempt.evidence.reason_code = KnowledgeReasonCode::BackendInvalidConfig;
            attempt.validation_error = Some(validation_error(
                attempt.evidence.backend_id.clone(),
                &attempt.evidence.source_label,
            ));
        }
    }
}

fn invalid_attempt(
    backend_id: Option<KnowledgeBackendId>,
    source_scope: KnowledgeBackendSourceScope,
    source_label: String,
    enabled: Option<bool>,
    required: Option<bool>,
    prompt_retrieval: Option<KnowledgePromptRetrievalPolicy>,
) -> ConfigAttempt {
    ConfigAttempt {
        validation_error: Some(validation_error(backend_id.clone(), &source_label)),
        evidence: KnowledgeConfigSourceEvidence {
            backend_id,
            source_scope,
            source_label,
            state: "invalid".to_owned(),
            final_source: false,
            shadowed_sources: Vec::new(),
            enabled,
            required,
            prompt_retrieval,
            reason_code: KnowledgeReasonCode::BackendInvalidConfig,
        },
        registration: None,
        check_registration: None,
    }
}

fn validation_error(
    backend_id: Option<KnowledgeBackendId>,
    source_label: &str,
) -> KnowledgeStaticValidationError {
    let message = format!("knowledge backend configuration rejected: {source_label}");
    KnowledgeStaticValidationError {
        backend_id,
        reason_code: KnowledgeReasonCode::BackendInvalidConfig,
        message: KnowledgeReasonMessage::new(message)
            .expect("bounded configuration source label produces a bounded message"),
    }
}

fn parse_prompt_retrieval(value: &str) -> Option<KnowledgePromptRetrievalPolicy> {
    match value {
        "disabled" => Some(KnowledgePromptRetrievalPolicy::Disabled),
        "automatic" => Some(KnowledgePromptRetrievalPolicy::Automatic),
        _ => None,
    }
}

const fn default_true() -> bool {
    true
}

fn default_prompt_retrieval() -> String {
    "disabled".to_owned()
}

fn default_max_query_bytes() -> usize {
    filesystem_knowledge_capabilities().max_query_bytes
}

fn default_max_top_k() -> usize {
    filesystem_knowledge_capabilities().max_top_k
}

fn default_max_result_count() -> usize {
    filesystem_knowledge_capabilities().max_result_count
}

fn default_max_result_bytes() -> usize {
    filesystem_knowledge_capabilities().max_result_bytes
}
