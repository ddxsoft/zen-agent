//! Trusted `animation.zen.link/v1` persistence for controlled Animation CLI runs.
//!
//! The pending link is written into the trusted config directory before the
//! execution confirmation is shown. Only after approval does dispatch activate
//! it under the run id bound to the approved execution plan.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::ProgramRegistration;

pub(crate) const ACTION_LINK_SCHEMA_VERSION: &str = "animation.zen.link/v1";
pub(crate) const RUN_SELECTOR: &str = "ANIMATION_CLI_ACTION_RUN_ID";
const PENDING_LINK_DIR: &str = "pending-action-links";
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
    pub context_id: String,
    pub actor_ref: String,
    pub project_id: String,
    pub input_fingerprint: String,
    pub expected_version: u64,
    pub execution_generation: u64,
    pub authorization_ref: String,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_observation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_read: Option<String>,
}

/// Trusted context captured before the approval card is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActionLinkIdentity {
    pub intent_id: String,
    pub zen_session_id: String,
    pub recovery_of: Option<String>,
    pub workspace_ref: String,
    pub context_id: String,
    pub actor_ref: String,
    pub project_id: String,
    pub input_fingerprint: String,
    pub expected_version: u64,
    pub execution_generation: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredContexts {
    active: Option<String>,
    #[serde(default)]
    contexts: BTreeMap<String, StoredContext>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredContext {
    actor_ref: Option<String>,
}

/// True when this registration is the controlled Animation CLI link adapter.
pub(crate) fn enabled(registration: &ProgramRegistration) -> bool {
    registration.config_dir.is_some()
        && registration.link_schema_version.as_deref() == Some(ACTION_LINK_SCHEMA_VERSION)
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

fn stored_contexts(config_dir: &Path) -> Result<StoredContexts> {
    let path = config_dir.join("contexts.json");
    if !path.is_file() {
        return Ok(StoredContexts {
            active: None,
            contexts: BTreeMap::new(),
        });
    }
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
    let config_dir = registration
        .config_dir
        .as_deref()
        .ok_or_else(|| anyhow!("program.action_context_missing"))?;
    let config_dir = Path::new(config_dir);
    let stored = stored_contexts(config_dir)?;
    let context_id = stored
        .active
        .clone()
        .unwrap_or_else(|| "default".to_owned());
    let active_context = stored.contexts.get(&context_id);
    let actor_ref = match registration
        .env
        .get("ANIMATION_CLI_ACTOR_ID")
        .filter(|value| !value.trim().is_empty())
    {
        Some(value) => value.clone(),
        None => active_context
            .and_then(|context| context.actor_ref.as_deref())
            .and_then(|reference| {
                registration
                    .env
                    .get(reference)
                    .cloned()
                    .or_else(|| std::env::var(reference).ok())
                    .or_else(|| {
                        (!registration.secret_env.contains_key(reference)
                            && !reference.trim().is_empty())
                        .then(|| reference.to_owned())
                    })
            })
            .ok_or_else(|| anyhow!("program.action_context_missing: actorRef"))?,
    };
    let project_id = registration
        .env
        .get("ANIMATION_CLI_PROJECT")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .ok_or_else(|| anyhow!("program.action_context_missing: projectId"))?;
    let workspace_ref = fs::canonicalize(authorization_root)
        .map_err(|_| anyhow!("program.action_context_missing: workspaceRef"))?
        .to_string_lossy()
        .into_owned();
    let expected_version = parse_positive_env(registration, "ANIMATION_ACTION_EXPECTED_VERSION")?;
    let execution_generation =
        parse_positive_env(registration, "ANIMATION_ACTION_EXECUTION_GENERATION")?;
    for (field, value) in [
        ("intentId", intent_id),
        ("zenSessionId", zen_session_id),
        ("workspaceRef", workspace_ref.as_str()),
        ("contextId", context_id.as_str()),
        ("actorRef", actor_ref.as_str()),
        ("projectId", project_id.as_str()),
        ("inputFingerprint", input_fingerprint),
    ] {
        bounded(field, value)?;
    }
    if let Some(recovery_of) = recovery_of {
        bounded("recoveryOf", recovery_of)?;
    }
    Ok(ActionLinkIdentity {
        intent_id: intent_id.to_owned(),
        zen_session_id: zen_session_id.to_owned(),
        recovery_of: recovery_of.map(str::to_owned),
        workspace_ref,
        context_id,
        actor_ref,
        project_id,
        input_fingerprint: input_fingerprint.to_owned(),
        expected_version,
        execution_generation,
    })
}

fn action_id_for(intent_id: &str, input_fingerprint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"zen-agent/animation-action/v1\0");
    hasher.update(intent_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(input_fingerprint.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("action_{}", &digest[..32])
}

fn link_from_identity(
    identity: &ActionLinkIdentity,
    authorization_ref: &str,
    revision: u64,
) -> ActionLinkRecord {
    ActionLinkRecord {
        schema_version: ACTION_LINK_SCHEMA_VERSION.to_owned(),
        intent_id: identity.intent_id.clone(),
        action_id: action_id_for(&identity.intent_id, &identity.input_fingerprint),
        zen_session_id: identity.zen_session_id.clone(),
        zen_program_run_id: None,
        recovery_of: identity.recovery_of.clone(),
        workspace_ref: identity.workspace_ref.clone(),
        context_id: identity.context_id.clone(),
        actor_ref: identity.actor_ref.clone(),
        project_id: identity.project_id.clone(),
        input_fingerprint: identity.input_fingerprint.clone(),
        expected_version: identity.expected_version,
        execution_generation: identity.execution_generation,
        authorization_ref: authorization_ref.to_owned(),
        revision,
        pipeline_id: None,
        local_operation_id: None,
        operation_id: None,
        run_id: None,
        last_observation: None,
        next_read: None,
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
    fs::create_dir_all(parent)?;
    ensure!(
        !fs::symlink_metadata(parent)?.is_symlink(),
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

fn config_root(registration: &ProgramRegistration) -> Result<&str> {
    registration
        .config_dir
        .as_deref()
        .ok_or_else(|| anyhow!("program.action_context_missing"))
}

pub(crate) fn pending_path(config_dir: &Path, request_id: &str) -> Result<PathBuf> {
    safe_request_id(request_id)?;
    Ok(config_dir
        .join(PENDING_LINK_DIR)
        .join(format!("{request_id}.json")))
}

fn active_path(config_dir: &Path, run_id: &str) -> Result<PathBuf> {
    safe_request_id(run_id)?;
    Ok(config_dir
        .join("action-links")
        .join(format!("{run_id}.json")))
}

fn previous(config_dir: &Path, run: &str) -> Result<ActionLinkRecord> {
    let path = active_path(config_dir, run)?;
    ensure!(
        !fs::symlink_metadata(config_dir.join("action-links"))?.is_symlink()
            && !fs::symlink_metadata(&path)?.is_symlink(),
        "program.action_link_invalid"
    );
    let link: ActionLinkRecord = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        link.schema_version == ACTION_LINK_SCHEMA_VERSION
            && link.zen_program_run_id.as_deref() == Some(run)
            && link.action_id == action_id_for(&link.intent_id, &link.input_fingerprint),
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
    let config_dir = Path::new(config_root(registration)?);
    // The new approval authorizes this recovery invocation only. It must never
    // replace the authority or fingerprint of the already accepted business action.
    let link = if let Some(run) = identity.recovery_of.as_deref() {
        let prior = previous(config_dir, run)?;
        ensure!(
            prior.intent_id == identity.intent_id
                && prior.workspace_ref == identity.workspace_ref
                && prior.context_id == identity.context_id
                && prior.actor_ref == identity.actor_ref
                && prior.project_id == identity.project_id
                && prior.execution_generation == identity.execution_generation
                && prior.expected_version == identity.expected_version,
            "program.action_binding_conflict"
        );
        inherit(prior, &identity.zen_session_id, run)?
    } else {
        link_from_identity(identity, request_id, 1)
    };
    let path = pending_path(config_dir, request_id)?;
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
    let config_dir = Path::new(config_root(registration)?);
    let pending = pending_path(config_dir, request_id)?;
    let bytes = fs::read(&pending).map_err(|_| anyhow!("program.action_link_missing"))?;
    let mut link: ActionLinkRecord =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("program.action_link_invalid"))?;
    ensure!(
        link.schema_version == ACTION_LINK_SCHEMA_VERSION
            && link.recovery_of.as_deref() == recovery_of
            && link.intent_id == intent_id
            && match recovery_of {
                Some(run) =>
                    link == inherit(previous(config_dir, run)?, &link.zen_session_id, run)?,
                None => link.authorization_ref == request_id,
            }
            && link.action_id == action_id_for(&link.intent_id, &link.input_fingerprint),
        "program.action_link_invalid"
    );
    link.revision = link
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow!("program.action_link_invalid"))?;
    link.zen_program_run_id = Some(zen_program_run_id.to_owned());
    write_json(&active_path(config_dir, zen_program_run_id)?, &link)?;
    Ok(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_id_is_stable_for_same_intent_and_fingerprint_and_changes_on_new_attempt() {
        let first = action_id_for("intent_1", "sha256:aaaa");
        assert_eq!(first, action_id_for("intent_1", "sha256:aaaa"));
        assert_ne!(first, action_id_for("intent_2", "sha256:aaaa"));
        assert_ne!(first, action_id_for("intent_1", "sha256:bbbb"));
        assert!(first.starts_with("action_"));
        assert!(first.len() <= MAX_FIELD_CHARS);
    }

    #[test]
    fn pending_link_paths_reject_traversal_request_ids() {
        let dir = Path::new("/tmp/config");
        assert!(pending_path(dir, "../escape").is_err());
        assert!(pending_path(dir, "request-1").is_ok());
    }
}
