//! Generic declarative pre-confirm action-link engine (v0.30.4).
//!
//! The pending link is written into the trusted config directory before the
//! execution confirmation is shown. Only after approval does dispatch activate
//! it under the run id bound to the approved execution plan. All schema
//! versions, directories, selector env names, and dynamic mapped fields come
//! from [`zen_agent_domain::PreConfirmLinkSpec`].

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{PreConfirmLinkSpec, ProgramRegistration};

const MAX_FIELD_CHARS: usize = 256;
const MAX_SAFE_NUMBER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionLinkRecord {
    pub schema_version: String,
    pub intent_id: String,
    pub action_id: String,
    pub zen_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zen_program_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_of: Option<String>,
    pub workspace_ref: String,
    pub input_fingerprint: String,
    pub authorization_ref: String,
    pub revision: u64,
    #[serde(flatten)]
    pub extra_fields: BTreeMap<String, serde_json::Value>,
}

/// Trusted context captured before the approval card is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionLinkIdentity {
    pub schema_version: String,
    pub intent_id: String,
    pub zen_session_id: String,
    pub recovery_of: Option<String>,
    pub workspace_ref: String,
    pub input_fingerprint: String,
    pub string_fields: BTreeMap<String, String>,
    pub u64_fields: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredContexts {
    active: Option<String>,
    #[serde(default)]
    contexts: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

/// True when this registration has an effective declarative pre-confirm link.
pub(crate) fn enabled(registration: &ProgramRegistration) -> bool {
    registration.config_dir.is_some() && registration.effective_pre_confirm_link().is_some()
}

fn effective_spec(registration: &ProgramRegistration) -> Result<&PreConfirmLinkSpec> {
    registration
        .effective_pre_confirm_link()
        .ok_or_else(|| anyhow!("program.action_context_missing"))
}

fn registration_config_dir(registration: &ProgramRegistration) -> Result<&Path> {
    registration
        .config_dir
        .as_deref()
        .map(Path::new)
        .ok_or_else(|| anyhow!("program.action_context_missing"))
}

fn bounded(field: &str, value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.chars().count() <= MAX_FIELD_CHARS
            && !value.chars().any(char::is_control),
        "program.action_context_missing: {field}"
    );
    Ok(())
}

fn parse_positive_env(registration: &ProgramRegistration, name: &str) -> Result<u64> {
    let value = match registration.env.get(name) {
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| anyhow!("program.action_context_missing: {name}"))?,
        None => 1,
    };
    ensure!(
        (1..=MAX_SAFE_NUMBER).contains(&value),
        "program.action_context_missing: {name}"
    );
    Ok(value)
}

fn is_sensitive_env_name(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("API_KEY")
        || upper.contains("CREDENTIAL")
        || upper.contains("PRIVATE")
        || upper.starts_with("AWS_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("ANTHROPIC_")
        || upper.starts_with("ZEN_AGENT_")
}

fn resolve_string_source(
    source: &str,
    registration: &ProgramRegistration,
    context_id: &str,
    active_context: Option<&BTreeMap<String, serde_json::Value>>,
) -> Option<String> {
    for segment in source.split('|') {
        if segment == "context_active" {
            return Some(context_id.to_owned());
        }
        if let Some(var_name) = segment.strip_prefix("env:") {
            if is_sensitive_env_name(var_name) || registration.secret_env.contains_key(var_name) {
                continue;
            }
            if let Some(value) = registration
                .env
                .get(var_name)
                .filter(|value| !value.trim().is_empty())
            {
                return Some(value.clone());
            }
        } else if let Some(field_key) = segment.strip_prefix("context_field:") {
            if let Some(raw_value) = active_context
                .and_then(|context| context.get(field_key))
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.trim().is_empty())
            {
                if registration.secret_env.contains_key(raw_value) {
                    continue;
                }
                if let Some(env_value) = registration
                    .env
                    .get(raw_value)
                    .filter(|value| !value.trim().is_empty())
                {
                    return Some(env_value.clone());
                }
                if is_valid_env_like_name(raw_value) && !is_sensitive_env_name(raw_value) {
                    if let Ok(host_value) = std::env::var(raw_value) {
                        if !host_value.trim().is_empty() {
                            return Some(host_value);
                        }
                    }
                }
                return Some(raw_value.to_owned());
            }
        }
    }
    None
}

fn is_valid_env_like_name(value: &str) -> bool {
    if value.is_empty() || value.len() > 128 {
        return false;
    }
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn validate_relative_action_path(value: &str) -> Result<()> {
    let bytes = value.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    ensure!(
        !value.is_empty()
            && value.len() <= 256
            && value.trim() == value
            && !value.chars().any(char::is_control)
            && !value.contains('\\')
            && !value.starts_with('/')
            && !has_drive_prefix
            && !Path::new(value).is_absolute()
            && !value
                .split('/')
                .any(|segment| {
                    segment.is_empty()
                        || segment == "."
                        || segment == ".."
                        || segment.ends_with('.')
                        || segment.ends_with(' ')
                }),
        "program.action_link_invalid"
    );
    Ok(())
}

fn canonical_config_dir(config_dir: &Path) -> Result<PathBuf> {
    let meta = fs::symlink_metadata(config_dir)
        .map_err(|_| anyhow!("program.action_context_missing"))?;
    ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_dir(),
        "program.action_context_missing"
    );
    fs::canonicalize(config_dir).map_err(|_| anyhow!("program.action_context_missing"))
}

fn ensure_safe_directory(config_dir: &Path, relative: &str) -> Result<PathBuf> {
    validate_relative_action_path(relative)?;
    let root = canonical_config_dir(config_dir)?;
    let mut current = root.clone();
    for segment in relative.split('/') {
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) => ensure!(
                !is_symlink_or_reparse(&meta) && meta.is_dir(),
                "program.action_link_invalid"
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => match fs::create_dir(&current) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            },
            Err(error) => return Err(error.into()),
        }
        let meta = fs::symlink_metadata(&current)
            .map_err(|_| anyhow!("program.action_link_invalid"))?;
        ensure!(
            !is_symlink_or_reparse(&meta) && meta.is_dir(),
            "program.action_link_invalid"
        );
    }
    let canonical = fs::canonicalize(&current).map_err(|_| anyhow!("program.action_link_invalid"))?;
    ensure!(canonical.starts_with(&root), "program.action_link_invalid");
    Ok(canonical)
}

fn safe_config_file(config_dir: &Path, relative: &str) -> Result<Option<PathBuf>> {
    validate_relative_action_path(relative)?;
    let root = canonical_config_dir(config_dir)?;
    let segments: Vec<&str> = relative.split('/').collect();
    let Some((file_name, directories)) = segments.split_last() else {
        return Err(anyhow!("program.action_link_invalid"));
    };
    let mut current = root.clone();
    for segment in directories {
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) => ensure!(
                !is_symlink_or_reparse(&meta) && meta.is_dir(),
                "program.action_link_invalid"
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    let path = current.join(file_name);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            ensure!(
                !is_symlink_or_reparse(&meta) && meta.is_file(),
                "program.action_link_invalid"
            );
            let canonical =
                fs::canonicalize(&path).map_err(|_| anyhow!("program.action_link_invalid"))?;
            ensure!(canonical.starts_with(&root), "program.action_link_invalid");
            Ok(Some(canonical))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn stored_contexts(config_dir: &Path, spec: &PreConfirmLinkSpec) -> Result<StoredContexts> {
    let Some(context_file) = spec.context_file.as_deref() else {
        return Ok(StoredContexts::default());
    };
    let Some(path) = safe_config_file(config_dir, context_file)? else {
        return Ok(StoredContexts::default());
    };
    let bytes = fs::read(&path).map_err(|_| anyhow!("program.action_context_missing"))?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("program.action_context_missing"))
}

/// Builds the action identity from trusted registration config + authorization root.
pub(crate) fn build_identity(
    registration: &ProgramRegistration,
    authorization_root: &Path,
    zen_session_id: &str,
    intent_id: &str,
    input_fingerprint: &str,
    recovery_of: Option<&str>,
) -> Result<ActionLinkIdentity> {
    let spec = effective_spec(registration)?;
    let schema_version = spec
        .schema_version
        .clone()
        .ok_or_else(|| anyhow!("program.action_context_missing"))?;
    let config_dir = registration_config_dir(registration)?;
    let stored = stored_contexts(config_dir, spec)?;
    let context_id = stored
        .active
        .clone()
        .unwrap_or_else(|| "default".to_owned());
    let active_context = stored.contexts.get(&context_id);
    let mut string_fields = BTreeMap::new();
    for (field, source) in &spec.string_env_fields {
        let Some(value) =
            resolve_string_source(source, registration, &context_id, active_context)
        else {
            return Err(anyhow!("program.action_context_missing: {field}"));
        };
        bounded(field, &value)?;
        string_fields.insert(field.clone(), value);
    }
    let mut u64_fields = BTreeMap::new();
    for (field, env_name) in &spec.u64_env_fields {
        let value = parse_positive_env(registration, env_name)?;
        u64_fields.insert(field.clone(), value);
    }
    let workspace_ref = fs::canonicalize(authorization_root)
        .map_err(|_| anyhow!("program.action_context_missing: workspaceRef"))?
        .to_string_lossy()
        .into_owned();
    for (field, value) in [
        ("intentId", intent_id),
        ("zenSessionId", zen_session_id),
        ("workspaceRef", workspace_ref.as_str()),
        ("inputFingerprint", input_fingerprint),
    ] {
        bounded(field, value)?;
    }
    if let Some(recovery_of) = recovery_of {
        bounded("recoveryOf", recovery_of)?;
    }
    Ok(ActionLinkIdentity {
        schema_version,
        intent_id: intent_id.to_owned(),
        zen_session_id: zen_session_id.to_owned(),
        recovery_of: recovery_of.map(str::to_owned),
        workspace_ref,
        input_fingerprint: input_fingerprint.to_owned(),
        string_fields,
        u64_fields,
    })
}

pub(crate) fn derive_action_id(
    action_id_domain: &str,
    intent_id: &str,
    input_fingerprint: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(action_id_domain.as_bytes());
    hasher.update(b"\0");
    hasher.update(intent_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(input_fingerprint.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("action_{}", &digest[..32])
}

fn extra_fields_from_identity(identity: &ActionLinkIdentity) -> BTreeMap<String, serde_json::Value> {
    let mut extra = BTreeMap::new();
    for (field, value) in &identity.string_fields {
        extra.insert(field.clone(), serde_json::Value::String(value.clone()));
    }
    for (field, value) in &identity.u64_fields {
        extra.insert(
            field.clone(),
            serde_json::Value::Number((*value).into()),
        );
    }
    extra
}

fn identity_dynamic_fields_match_prior(
    prior: &ActionLinkRecord,
    identity: &ActionLinkIdentity,
) -> bool {
    identity.string_fields.iter().all(|(field, value)| {
        prior.extra_fields.get(field) == Some(&serde_json::Value::String(value.clone()))
    }) && identity.u64_fields.iter().all(|(field, value)| {
        prior
            .extra_fields
            .get(field)
            .and_then(serde_json::Value::as_u64)
            == Some(*value)
    })
}

fn link_from_identity(
    identity: &ActionLinkIdentity,
    action_id_domain: &str,
    authorization_ref: &str,
    revision: u64,
) -> ActionLinkRecord {
    ActionLinkRecord {
        schema_version: identity.schema_version.clone(),
        intent_id: identity.intent_id.clone(),
        action_id: derive_action_id(
            action_id_domain,
            &identity.intent_id,
            &identity.input_fingerprint,
        ),
        zen_session_id: identity.zen_session_id.clone(),
        zen_program_run_id: None,
        recovery_of: identity.recovery_of.clone(),
        workspace_ref: identity.workspace_ref.clone(),
        input_fingerprint: identity.input_fingerprint.clone(),
        authorization_ref: authorization_ref.to_owned(),
        revision,
        extra_fields: extra_fields_from_identity(identity),
    }
}

fn safe_request_id(request_id: &str) -> Result<()> {
    ensure!(
        !request_id.is_empty()
            && request_id.len() <= 128
            && request_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "program.action_link_invalid"
    );
    Ok(())
}

fn write_json(path: &Path, value: &ActionLinkRecord) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("program.action_link_invalid"))?;
    let parent_meta = fs::symlink_metadata(parent)?;
    ensure!(
        !is_symlink_or_reparse(&parent_meta) && parent_meta.is_dir(),
        "program.action_link_invalid"
    );
    let bytes = serde_json::to_vec_pretty(value)?;
    // No run can replace another run's binding, even on concurrent activation.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn pending_path(
    config_dir: &Path,
    spec: &PreConfirmLinkSpec,
    request_id: &str,
) -> Result<PathBuf> {
    safe_request_id(request_id)?;
    let directory = ensure_safe_directory(config_dir, &spec.pending_dir)?;
    Ok(directory.join(format!("{request_id}.json")))
}

fn active_path(
    config_dir: &Path,
    spec: &PreConfirmLinkSpec,
    run_id: &str,
) -> Result<PathBuf> {
    safe_request_id(run_id)?;
    let directory = ensure_safe_directory(config_dir, &spec.active_dir)?;
    Ok(directory.join(format!("{run_id}.json")))
}

fn previous(
    config_dir: &Path,
    spec: &PreConfirmLinkSpec,
    run: &str,
) -> Result<ActionLinkRecord> {
    let path = active_path(config_dir, spec, run)?;
    let meta = fs::symlink_metadata(&path).map_err(|_| anyhow!("program.action_link_invalid"))?;
    ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_file(),
        "program.action_link_invalid"
    );
    let link: ActionLinkRecord = serde_json::from_slice(&fs::read(&path)?)?;
    ensure!(
        spec.schema_version.as_deref() == Some(link.schema_version.as_str())
            && link.zen_program_run_id.as_deref() == Some(run)
            && link.action_id
                == derive_action_id(
                    &spec.action_id_domain,
                    &link.intent_id,
                    &link.input_fingerprint,
                ),
        "program.action_link_invalid"
    );
    Ok(link)
}

fn inherit(mut prior: ActionLinkRecord, session: &str, run: &str) -> Result<ActionLinkRecord> {
    prior.recovery_of = Some(run.to_owned());
    prior.zen_program_run_id = None;
    prior.zen_session_id = session.to_owned();
    prior.revision = prior
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("program.action_link_invalid"))?;
    Ok(prior)
}

/// Saves the pending link before the approval card is presented.
pub(crate) fn write_pending(
    registration: &ProgramRegistration,
    request_id: &str,
    identity: &ActionLinkIdentity,
) -> Result<ActionLinkRecord> {
    let spec = effective_spec(registration)?;
    let config_dir = registration_config_dir(registration)?;
    // The new approval authorizes this recovery invocation only. It must never
    // replace the authority or fingerprint of the already accepted action.
    let link = if let Some(run) = identity.recovery_of.as_deref() {
        let prior = previous(config_dir, spec, run)?;
        ensure!(
            prior.intent_id == identity.intent_id
                && prior.workspace_ref == identity.workspace_ref
                && identity_dynamic_fields_match_prior(&prior, identity),
            "program.action_binding_conflict"
        );
        inherit(prior, &identity.zen_session_id, run)?
    } else {
        link_from_identity(identity, &spec.action_id_domain, request_id, 1)
    };
    let path = pending_path(config_dir, spec, request_id)?;
    write_json(&path, &link)?;
    Ok(link)
}

/// Activates the approved link for the CLI immediately before dispatch.
pub(crate) fn activate(
    registration: &ProgramRegistration,
    request_id: &str,
    zen_program_run_id: &str,
    recovery_of: Option<&str>,
    intent_id: &str,
) -> Result<ActionLinkRecord> {
    let spec = effective_spec(registration)?;
    let config_dir = registration_config_dir(registration)?;
    let pending = pending_path(config_dir, spec, request_id)?;
    let meta = fs::symlink_metadata(&pending).map_err(|_| anyhow!("program.action_link_missing"))?;
    ensure!(
        !is_symlink_or_reparse(&meta) && meta.is_file(),
        "program.action_link_invalid"
    );
    let bytes = fs::read(&pending).map_err(|_| anyhow!("program.action_link_missing"))?;
    let mut link: ActionLinkRecord =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("program.action_link_invalid"))?;
    ensure!(
        spec.schema_version.as_deref() == Some(link.schema_version.as_str())
            && link.recovery_of.as_deref() == recovery_of
            && link.intent_id == intent_id
            && match recovery_of {
                Some(run) =>
                    link == inherit(previous(config_dir, spec, run)?, &link.zen_session_id, run)?,
                None => link.authorization_ref == request_id,
            }
            && link.action_id
                == derive_action_id(
                    &spec.action_id_domain,
                    &link.intent_id,
                    &link.input_fingerprint,
                ),
        "program.action_link_invalid"
    );
    link.revision = link
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("program.action_link_invalid"))?;
    link.zen_program_run_id = Some(zen_program_run_id.to_owned());
    write_json(&active_path(config_dir, spec, zen_program_run_id)?, &link)?;
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::SecurityDigest;

    #[test]
    fn action_id_is_stable_for_same_intent_and_fingerprint_and_changes_on_new_attempt() {
        let domain = "zen-agent/custom-action/v1";
        let first = derive_action_id(domain, "intent_1", "sha256:aaaa");
        assert_eq!(first, derive_action_id(domain, "intent_1", "sha256:aaaa"));
        assert_ne!(first, derive_action_id(domain, "intent_2", "sha256:aaaa"));
        assert_ne!(first, derive_action_id(domain, "intent_1", "sha256:bbbb"));
        assert_ne!(
            first,
            derive_action_id("zen-agent/other-action/v1", "intent_1", "sha256:aaaa")
        );
        assert!(first.starts_with("action_"));
        assert!(first.len() <= MAX_FIELD_CHARS);
    }

    #[test]
    fn pending_link_paths_reject_traversal_request_ids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = PreConfirmLinkSpec {
            pending_dir: "pending-action-links".to_owned(),
            ..PreConfirmLinkSpec::default()
        };
        assert!(pending_path(dir.path(), &spec, "../escape").is_err());
        assert!(pending_path(dir.path(), &spec, "request-1").is_ok());
    }

    fn custom_registration(config_dir: &Path) -> ProgramRegistration {
        let digest = SecurityDigest::parse(format!("sha256:{}", "a".repeat(64))).expect("digest");
        serde_json::from_value(serde_json::json!({
            "id": "customcli",
            "display_name": "Custom CLI",
            "executable": "/bin/customcli",
            "executable_sha256": digest,
            "cwd_relative": ".",
            "allowed_origins": ["local_interactive"],
            "config_dir": config_dir.to_string_lossy(),
            "timeout_secs": 30,
            "max_output_bytes": 4096,
            "max_stdin_bytes": 0,
            "max_file_size_bytes": 4096,
            "env": {
                "CUSTOM_CLI_ACTOR_ID": "actor_1",
                "CUSTOM_CLI_PROJECT": "project_1",
                "CUSTOM_EXPECTED_VERSION": "5",
                "CUSTOM_EXECUTION_GENERATION": "2"
            },
            "subcommands": { "apply": "write" },
            "pre_confirm_link": {
                "enabled": true,
                "schema_version": "custom.cli.link/v1",
                "run_selector_env": "CUSTOM_CLI_RUN_ID",
                "pending_dir": "custom-pending",
                "active_dir": "custom-active",
                "action_id_domain": "zen-agent/custom-cli-action/v1",
                "context_file": "contexts.json",
                "string_env_fields": {
                    "contextId": "context_active",
                    "actorRef": "env:CUSTOM_CLI_ACTOR_ID|context_field:actorRef",
                    "projectId": "env:CUSTOM_CLI_PROJECT"
                },
                "u64_env_fields": {
                    "expectedVersion": "CUSTOM_EXPECTED_VERSION",
                    "executionGeneration": "CUSTOM_EXECUTION_GENERATION"
                }
            }
        }))
        .expect("registration")
    }

    #[test]
    fn generic_pre_confirm_link_persists_and_activates_custom_schema_fields() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config_dir = dir.path().join("cli-config");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&config_dir)?;
        fs::create_dir_all(&workspace)?;
        fs::write(
            config_dir.join("contexts.json"),
            serde_json::to_vec(&serde_json::json!({
                "active": "context_custom",
                "contexts": {
                    "context_custom": { "actorRef": "ignored_context_value" }
                }
            }))?,
        )?;
        let registration = custom_registration(&config_dir);
        assert!(enabled(&registration));
        let spec = registration
            .effective_pre_confirm_link()
            .expect("effective spec");

        let identity = build_identity(
            &registration,
            &workspace,
            "session_custom",
            "intent_custom",
            "sha256:fingerprint",
            None,
        )?;
        assert_eq!(identity.string_fields["contextId"], "context_custom");
        assert_eq!(identity.string_fields["actorRef"], "actor_1");
        assert_eq!(identity.string_fields["projectId"], "project_1");
        assert_eq!(identity.u64_fields["expectedVersion"], 5);
        assert_eq!(identity.u64_fields["executionGeneration"], 2);

        let pending = write_pending(&registration, "request_custom_1", &identity)?;
        assert_eq!(pending.schema_version, "custom.cli.link/v1");
        assert_eq!(pending.revision, 1);
        let pending_file = config_dir.join("custom-pending").join("request_custom_1.json");
        assert!(pending_file.is_file(), "pending link must be persisted");
        let pending_json: serde_json::Value = serde_json::from_slice(&fs::read(&pending_file)?)?;
        assert_eq!(pending_json["schemaVersion"], "custom.cli.link/v1");
        assert_eq!(pending_json["intentId"], "intent_custom");
        assert_eq!(pending_json["zenSessionId"], "session_custom");
        assert_eq!(pending_json["authorizationRef"], "request_custom_1");
        assert_eq!(pending_json["contextId"], "context_custom");
        assert_eq!(pending_json["actorRef"], "actor_1");
        assert_eq!(pending_json["projectId"], "project_1");
        assert_eq!(pending_json["expectedVersion"], 5);
        assert_eq!(pending_json["executionGeneration"], 2);
        assert_eq!(
            pending_json["actionId"],
            derive_action_id(
                &spec.action_id_domain,
                "intent_custom",
                "sha256:fingerprint"
            )
        );
        assert!(!config_dir.join("custom-active").exists());

        let active = activate(
            &registration,
            "request_custom_1",
            "run_custom_1",
            None,
            "intent_custom",
        )?;
        assert_eq!(active.revision, 2);
        assert_eq!(active.zen_program_run_id.as_deref(), Some("run_custom_1"));
        let active_file = config_dir.join("custom-active").join("run_custom_1.json");
        assert!(active_file.is_file(), "active link must be written");
        let active_json: serde_json::Value = serde_json::from_slice(&fs::read(&active_file)?)?;
        assert_eq!(active_json["schemaVersion"], "custom.cli.link/v1");
        assert_eq!(active_json["zenProgramRunId"], "run_custom_1");
        assert_eq!(active_json["revision"], 2);
        assert_eq!(active_json["contextId"], "context_custom");
        assert_eq!(active_json["actorRef"], "actor_1");
        assert_eq!(active_json["projectId"], "project_1");
        assert_eq!(active_json["expectedVersion"], 5);
        assert_eq!(active_json["executionGeneration"], 2);
        Ok(())
    }

    #[test]
    fn context_field_resolves_env_reference_and_refuses_secret_names() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config_dir = dir.path().join("cli-config");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&config_dir)?;
        fs::create_dir_all(&workspace)?;
        fs::write(
            config_dir.join("contexts.json"),
            serde_json::to_vec(&serde_json::json!({
                "active": "context_custom",
                "contexts": {
                    "context_custom": { "actorRef": "CUSTOM_ACTOR_REF" }
                }
            }))?,
        )?;
        let mut registration = custom_registration(&config_dir);
        registration.env.remove("CUSTOM_CLI_ACTOR_ID");
        registration
            .env
            .insert("CUSTOM_ACTOR_REF".to_owned(), "actor_indirect".to_owned());
        let identity = build_identity(
            &registration,
            &workspace,
            "session_custom",
            "intent_custom",
            "sha256:fingerprint",
            None,
        )?;
        assert_eq!(identity.string_fields["actorRef"], "actor_indirect");

        registration
            .secret_env
            .insert("CUSTOM_SECRET_ACTOR".to_owned(), "custom.secret".to_owned());
        fs::write(
            config_dir.join("contexts.json"),
            serde_json::to_vec(&serde_json::json!({
                "active": "context_custom",
                "contexts": {
                    "context_custom": { "actorRef": "CUSTOM_SECRET_ACTOR" }
                }
            }))?,
        )?;
        let error = build_identity(
            &registration,
            &workspace,
            "session_custom",
            "intent_custom",
            "sha256:fingerprint",
            None,
        )
        .expect_err("a secret_env key must never resolve into the action link");
        assert!(
            error.to_string().contains("program.action_context_missing: actorRef"),
            "unexpected error: {error}"
        );
        Ok(())
    }

    #[test]
    fn generic_pre_confirm_link_recovery_inherits_and_rejects_dynamic_mismatch() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config_dir = dir.path().join("cli-config");
        let workspace = dir.path().join("workspace");
        fs::create_dir_all(&config_dir)?;
        fs::create_dir_all(&workspace)?;
        fs::write(
            config_dir.join("contexts.json"),
            serde_json::to_vec(&serde_json::json!({
                "active": "context_custom",
                "contexts": {
                    "context_custom": { "actorRef": "ignored_context_value" }
                }
            }))?,
        )?;
        let registration = custom_registration(&config_dir);
        let identity = build_identity(
            &registration,
            &workspace,
            "session_custom",
            "intent_recovery",
            "sha256:fingerprint_1",
            None,
        )?;
        write_pending(&registration, "request_recovery_1", &identity)?;
        let first_active = activate(
            &registration,
            "request_recovery_1",
            "run_recovery_1",
            None,
            "intent_recovery",
        )?;
        let recovery_identity = build_identity(
            &registration,
            &workspace,
            "session_custom",
            "intent_recovery",
            "sha256:fingerprint_2",
            Some("run_recovery_1"),
        )?;
        let pending = write_pending(&registration, "request_recovery_2", &recovery_identity)?;
        assert_eq!(pending.recovery_of.as_deref(), Some("run_recovery_1"));
        assert_eq!(pending.extra_fields, first_active.extra_fields);
        let second_active = activate(
            &registration,
            "request_recovery_2",
            "run_recovery_2",
            Some("run_recovery_1"),
            "intent_recovery",
        )?;
        assert_eq!(second_active.recovery_of.as_deref(), Some("run_recovery_1"));
        assert_eq!(
            second_active.zen_program_run_id.as_deref(),
            Some("run_recovery_2")
        );
        assert_eq!(
            second_active.extra_fields.get("actorRef"),
            Some(&serde_json::Value::String("actor_1".to_owned()))
        );
        assert!(config_dir
            .join("custom-active")
            .join("run_recovery_2.json")
            .is_file());

        let mut mismatched = registration.clone();
        mismatched
            .env
            .insert("CUSTOM_CLI_ACTOR_ID".to_owned(), "actor_other".to_owned());
        let bad_identity = build_identity(
            &mismatched,
            &workspace,
            "session_custom",
            "intent_recovery",
            "sha256:fingerprint_3",
            Some("run_recovery_1"),
        )?;
        let error = write_pending(&mismatched, "request_recovery_3", &bad_identity)
            .expect_err("dynamic field drift must fail closed");
        assert!(
            error.to_string().contains("program.action_binding_conflict"),
            "unexpected error: {error}"
        );
        Ok(())
    }

    #[test]
    fn custom_spec_enables_custom_cli_without_business_literals() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registration = custom_registration(dir.path());
        let spec = registration
            .effective_pre_confirm_link()
            .expect("effective spec");
        assert_eq!(spec.run_selector_env.as_deref(), Some("CUSTOM_CLI_RUN_ID"));
        assert_eq!(spec.pending_dir, "custom-pending");
        assert_eq!(spec.active_dir, "custom-active");
        assert!(!enabled(&custom_registration_without_spec(dir.path())));
    }

    fn custom_registration_without_spec(config_dir: &Path) -> ProgramRegistration {
        let mut registration = custom_registration(config_dir);
        registration.pre_confirm_link = None;
        registration
    }
}
