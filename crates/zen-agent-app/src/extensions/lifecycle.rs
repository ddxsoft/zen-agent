use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExecutableSourceLifecycleAction, ExecutableSourceLifecycleEvidence,
    ExecutableSourceLifecycleReasonCode, ExecutableSourceLifecycleSnapshot,
    ExecutableSourceReasonCode, ExecutableSourceState, LocalExecutableSourceSnapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableSourceRollbackEvidenceRequest {
    pub source_kind: String,
    pub source_id: String,
    pub reason: String,
    pub rollback_posture: String,
    pub operator_intent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExecutableSourceLifecycleProjection {
    pub state: String,
    pub recoverable: bool,
    pub rollback_posture: String,
    pub next_action: Option<String>,
}

pub(crate) fn build_executable_source_lifecycle_snapshot(
    source: &LocalExecutableSourceSnapshot,
    latest_transition: Option<ExecutableSourceLifecycleEvidence>,
) -> ExecutableSourceLifecycleSnapshot {
    let projection = project_lifecycle_state(source, latest_transition.as_ref());
    ExecutableSourceLifecycleSnapshot {
        source_kind: source.source_kind.as_str().to_owned(),
        source_id: source.source_id.clone(),
        state: projection.state,
        recoverable: projection.recoverable,
        rollback_posture: projection.rollback_posture,
        latest_transition,
        next_action: projection.next_action,
    }
}

pub(crate) fn build_executable_source_lifecycle_evidence(
    workspace_id: String,
    source: &LocalExecutableSourceSnapshot,
    previous: Option<&ExecutableSourceLifecycleEvidence>,
    action: ExecutableSourceLifecycleAction,
    reason_code: ExecutableSourceLifecycleReasonCode,
    reason: String,
    operator_intent_id: Option<String>,
    rollback_posture: String,
) -> Result<ExecutableSourceLifecycleEvidence> {
    let previous_state = previous
        .map(|evidence| evidence.next_state.clone())
        .unwrap_or_else(|| source.state.as_str().to_owned());
    let next_state = next_state_for_action(source, action);
    Ok(ExecutableSourceLifecycleEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        workspace_id,
        source_kind: source.source_kind.as_str().to_owned(),
        source_id: source.source_id.clone(),
        tool_names: source
            .tools
            .iter()
            .map(|tool| tool.normalized_tool_name.clone())
            .collect(),
        action: action.as_str().to_owned(),
        previous_state,
        next_state: next_state.clone(),
        reason_code: reason_code.as_str().to_owned(),
        reason,
        operator_intent_id,
        trust_state: source.trust_policy_ref.clone(),
        credential_refs: source
            .tools
            .iter()
            .flat_map(|tool| tool.required_env_names.clone())
            .collect(),
        manifest_digest: executable_source_manifest_digest(source),
        tool_metadata_digest: executable_source_tool_metadata_digest(source),
        rollback_posture,
        next_action: next_action_for_state(&next_state),
        recorded_at: now_rfc3339()?,
    })
}

pub(crate) fn ensure_recoverable_manifest(
    source: &LocalExecutableSourceSnapshot,
    latest: Option<&ExecutableSourceLifecycleEvidence>,
) -> Result<()> {
    let Some(latest) = latest else {
        return Ok(());
    };
    if latest.reason_code != ExecutableSourceLifecycleReasonCode::RuntimeDegraded.as_str() {
        return Ok(());
    }
    let current_digest = executable_source_manifest_digest(source);
    if latest.manifest_digest != current_digest {
        return Err(anyhow!(
            "{}: manifest digest changed since degradation",
            ExecutableSourceLifecycleReasonCode::ManifestDigestChanged.as_str()
        ));
    }
    Ok(())
}

pub(crate) fn overlay_executable_lifecycle_on_sources(
    mut sources: Vec<LocalExecutableSourceSnapshot>,
    latest_by_source: &std::collections::BTreeMap<
        (String, String),
        ExecutableSourceLifecycleEvidence,
    >,
) -> Vec<LocalExecutableSourceSnapshot> {
    for source in &mut sources {
        let key = (
            source.source_kind.as_str().to_owned(),
            source.source_id.clone(),
        );
        let Some(evidence) = latest_by_source.get(&key) else {
            continue;
        };
        match evidence.next_state.as_str() {
            "disabled" => apply_source_state(
                source,
                ExecutableSourceState::Disabled,
                ExecutableSourceReasonCode::ConfigDisabled,
                evidence.next_action.clone(),
            ),
            "degraded" | "rollback_blocked" => apply_source_state(
                source,
                ExecutableSourceState::Degraded,
                ExecutableSourceReasonCode::RuntimeDegraded,
                evidence.next_action.clone(),
            ),
            "catalog_visible" | "configured" => {}
            _ => {}
        }
    }
    sources
}

pub(crate) fn executable_source_manifest_digest(source: &LocalExecutableSourceSnapshot) -> String {
    let value = serde_json::json!({
        "source_kind": source.source_kind.as_str(),
        "source_id": source.source_id,
        "source_version": source.source_version,
        "display_name": source.display_name,
        "tool_count": source.tool_count,
        "tools": source.tools.iter().map(|tool| serde_json::json!({
            "tool_stable_id": tool.tool_stable_id,
            "source_version": tool.source_version,
            "input_schema_version": tool.input_schema_version,
            "output_contract_version": tool.output_contract_version,
            "entrypoint_command": tool.entrypoint.command,
            "entrypoint_args": tool.entrypoint.args,
            "working_dir_ref": tool.entrypoint.working_dir_ref,
        })).collect::<Vec<_>>(),
    });
    format_sha256(&value.to_string())
}

pub(crate) fn executable_source_tool_metadata_digest(
    source: &LocalExecutableSourceSnapshot,
) -> String {
    let value = serde_json::json!({
        "source_kind": source.source_kind.as_str(),
        "source_id": source.source_id,
        "tools": source.tools.iter().map(|tool| serde_json::json!({
            "normalized_tool_name": tool.normalized_tool_name,
            "permission_level": tool.permission_level.as_str(),
            "toolset": tool.toolset,
            "required_sandbox_capabilities": tool.required_sandbox_capabilities,
            "requires_approval_hint": tool.requires_approval_hint,
            "required_env_names": tool.required_env_names,
            "required_config_keys": tool.required_config_keys,
            "trust_policy_ref": tool.trust_policy_ref,
            "redaction_marker": tool.redaction_marker,
        })).collect::<Vec<_>>(),
    });
    format_sha256(&value.to_string())
}

fn project_lifecycle_state(
    source: &LocalExecutableSourceSnapshot,
    latest: Option<&ExecutableSourceLifecycleEvidence>,
) -> ExecutableSourceLifecycleProjection {
    let Some(latest) = latest else {
        return ExecutableSourceLifecycleProjection {
            state: source.state.as_str().to_owned(),
            recoverable: false,
            rollback_posture: "none".to_owned(),
            next_action: source.next_action.clone(),
        };
    };
    let recoverable = latest.reason_code
        == ExecutableSourceLifecycleReasonCode::RuntimeDegraded.as_str()
        && latest.manifest_digest == executable_source_manifest_digest(source);
    ExecutableSourceLifecycleProjection {
        state: latest.next_state.clone(),
        recoverable,
        rollback_posture: latest.rollback_posture.clone(),
        next_action: latest.next_action.clone(),
    }
}

fn next_state_for_action(
    source: &LocalExecutableSourceSnapshot,
    action: ExecutableSourceLifecycleAction,
) -> String {
    match action {
        ExecutableSourceLifecycleAction::Enable | ExecutableSourceLifecycleAction::Recover => {
            source.state.as_str().to_owned()
        }
        ExecutableSourceLifecycleAction::Disable => "disabled".to_owned(),
        ExecutableSourceLifecycleAction::Degrade => "degraded".to_owned(),
        ExecutableSourceLifecycleAction::RecordRollback => "rollback_blocked".to_owned(),
    }
}

fn next_action_for_state(state: &str) -> Option<String> {
    match state {
        "disabled" => Some("enable".to_owned()),
        "degraded" => Some("recover".to_owned()),
        "rollback_blocked" => Some("manual_review".to_owned()),
        _ => None,
    }
}

fn apply_source_state(
    source: &mut LocalExecutableSourceSnapshot,
    state: ExecutableSourceState,
    reason_code: ExecutableSourceReasonCode,
    next_action: Option<String>,
) {
    source.enabled = false;
    source.state = state;
    source.reason_code = reason_code;
    source.next_action = next_action;
    for tool in &mut source.tools {
        tool.state = state;
        tool.reason_code = reason_code;
    }
}

fn format_sha256(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

fn now_rfc3339() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?)
}
