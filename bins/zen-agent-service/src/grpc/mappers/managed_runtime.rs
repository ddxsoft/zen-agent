#[allow(unused_imports)]
use super::super::*;

pub(crate) fn parse_managed_runtime_kind(value: &str) -> anyhow::Result<ManagedRuntimeKind> {
    match value {
        "node" => Ok(ManagedRuntimeKind::Node),
        "python" => Ok(ManagedRuntimeKind::Python),
        _ => Err(anyhow::anyhow!(
            "unsupported managed runtime kind `{value}`"
        )),
    }
}

pub(crate) fn managed_runtime_bootstrap_evidence_json(
    evidence: &RuntimeBootstrapEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

pub(crate) fn managed_runtime_resolution_evidence_json(
    evidence: &RuntimeResolutionEvidence,
) -> serde_json::Result<String> {
    serde_json::to_string(&serde_json::json!({
        "runtime_kind": evidence.runtime_kind.as_str(),
        "required_version": evidence.required_version,
        "resolved_version": evidence.resolved_version,
        "state": evidence.state.as_str(),
        "source": evidence.source.as_str(),
        "cache_key": evidence.cache_key,
        "checksum_state": evidence.checksum_state,
        "download_source_label": evidence.download_source_label,
        "path_label": evidence.path_label,
        "reason_code": evidence.reason_code.as_str(),
        "operator_hint": evidence.operator_hint,
        "side_effects": evidence.side_effects.as_str(),
    }))
}

pub(crate) fn map_managed_runtime_status_snapshot(
    snapshot: zen_agent_app::ManagedRuntimeStatusSnapshot,
) -> ProtoManagedRuntimeStatusSnapshot {
    let latest = snapshot.latest_bootstrap;
    ProtoManagedRuntimeStatusSnapshot {
        runtime_kind: snapshot.runtime_kind,
        enabled: snapshot.enabled,
        required_version: snapshot.required_version,
        resolution_state: snapshot.resolution_state,
        resolution_source: snapshot.resolution_source,
        reason_code: snapshot.reason_code,
        resolved_version: snapshot.resolved_version,
        path_label: snapshot.path_label,
        cache_key: snapshot.cache_key,
        checksum_state: snapshot.checksum_state,
        download_source_label: snapshot.download_source_label,
        operator_hint: snapshot.operator_hint,
        side_effects: snapshot.side_effects,
        latest_bootstrap_state: latest.as_ref().map(|bootstrap| bootstrap.state.clone()),
        latest_bootstrap_reason_code: latest
            .as_ref()
            .map(|bootstrap| bootstrap.reason_code.clone()),
        latest_bootstrap_source: latest.as_ref().map(|bootstrap| bootstrap.source.clone()),
        latest_bootstrap_cache_key: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.cache_key.clone()),
        latest_bootstrap_checksum_state: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.checksum_state.clone()),
        latest_bootstrap_download_source_label: latest
            .as_ref()
            .and_then(|bootstrap| bootstrap.download_source_label.clone()),
        latest_bootstrap_path_label: latest.and_then(|bootstrap| bootstrap.path_label),
    }
}

pub(crate) fn map_runtime_source_policy_snapshot(
    policy_id: &str,
    policy: RuntimeSourcePolicy,
) -> RuntimeSourcePolicySnapshot {
    RuntimeSourcePolicySnapshot {
        policy_id: policy_id.to_owned(),
        enabled: policy.enabled,
        offline_mode: policy.offline_mode,
        rules: policy
            .allowlist
            .into_iter()
            .map(|rule| RuntimeSourcePolicyRuleSnapshot {
                source_label: rule.source_label,
                url_prefix: rule.url_prefix,
                required_checksum: rule.required_checksum,
                supported_platforms: rule.supported_platforms,
            })
            .collect(),
    }
}

pub(crate) fn map_runtime_cache_entry_snapshot(
    entry: RuntimeCacheEntrySnapshot,
) -> ProtoRuntimeCacheEntrySnapshot {
    ProtoRuntimeCacheEntrySnapshot {
        runtime_kind: entry.runtime_kind.as_str().to_owned(),
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: entry.manifest_status.as_str().to_owned(),
        verification_state: entry
            .verification_state
            .map(|state| state.as_str().to_owned()),
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: entry.reason_code.as_str().to_owned(),
        operator_hint: entry.operator_hint,
    }
}

pub(crate) fn map_runtime_cache_prune_proposal(
    proposal: RuntimeCachePruneProposal,
) -> RuntimeCachePruneProposalSnapshot {
    RuntimeCachePruneProposalSnapshot {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(map_runtime_cache_entry_snapshot)
            .collect(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        requires_operator_intent: proposal.requires_operator_intent,
    }
}

pub(crate) fn map_runtime_cache_cleanup_evidence(
    evidence: RuntimeCacheCleanupEvidence,
) -> RuntimeCacheCleanupEvidenceSnapshot {
    RuntimeCacheCleanupEvidenceSnapshot {
        proposal_id: evidence.proposal_id,
        applied: evidence.applied,
        deleted_cache_keys: evidence.deleted_cache_keys,
        skipped_cache_keys: evidence.skipped_cache_keys,
        reason_code: evidence.reason_code.as_str().to_owned(),
        operator_hint: evidence.operator_hint,
    }
}

pub(crate) fn runtime_cache_prune_proposal_from_proto(
    proposal: RuntimeCachePruneProposalSnapshot,
) -> Result<RuntimeCachePruneProposal, tonic::Status> {
    Ok(RuntimeCachePruneProposal {
        proposal_id: proposal.proposal_id,
        dry_run: proposal.dry_run,
        entries: proposal
            .entries
            .into_iter()
            .map(runtime_cache_entry_from_proto)
            .collect::<Result<Vec<_>, _>>()?,
        reason_code: parse_runtime_cache_reason_code(&proposal.reason_code)?,
        requires_operator_intent: proposal.requires_operator_intent,
    })
}

pub(crate) fn runtime_cache_entry_from_proto(
    entry: ProtoRuntimeCacheEntrySnapshot,
) -> Result<RuntimeCacheEntrySnapshot, tonic::Status> {
    Ok(RuntimeCacheEntrySnapshot {
        runtime_kind: parse_managed_runtime_kind(&entry.runtime_kind).map_err(internal_error)?,
        cache_key: entry.cache_key,
        required_version: entry.required_version,
        resolved_version: entry.resolved_version,
        manifest_status: parse_runtime_cache_manifest_status(&entry.manifest_status)?,
        verification_state: entry
            .verification_state
            .as_deref()
            .map(parse_runtime_cache_verification_state)
            .transpose()?,
        checksum_state: entry.checksum_state,
        source_label: entry.source_label,
        path_label: entry.path_label,
        reason_code: parse_runtime_cache_reason_code(&entry.reason_code)?,
        operator_hint: entry.operator_hint,
    })
}

pub(crate) fn parse_runtime_cache_manifest_status(
    value: &str,
) -> Result<RuntimeCacheManifestStatus, tonic::Status> {
    match value {
        "present" => Ok(RuntimeCacheManifestStatus::Present),
        "missing" => Ok(RuntimeCacheManifestStatus::Missing),
        "corrupt" => Ok(RuntimeCacheManifestStatus::Corrupt),
        "incompatible" => Ok(RuntimeCacheManifestStatus::Incompatible),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache manifest status",
        )),
    }
}

pub(crate) fn parse_runtime_cache_verification_state(
    value: &str,
) -> Result<RuntimeCacheVerificationState, tonic::Status> {
    match value {
        "verified" => Ok(RuntimeCacheVerificationState::Verified),
        "checksum_missing" => Ok(RuntimeCacheVerificationState::ChecksumMissing),
        "checksum_mismatch" => Ok(RuntimeCacheVerificationState::ChecksumMismatch),
        "version_mismatch" => Ok(RuntimeCacheVerificationState::VersionMismatch),
        "executable_missing" => Ok(RuntimeCacheVerificationState::ExecutableMissing),
        "manifest_corrupt" => Ok(RuntimeCacheVerificationState::ManifestCorrupt),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache verification state",
        )),
    }
}

pub(crate) fn parse_runtime_cache_reason_code(
    value: &str,
) -> Result<RuntimeCacheLifecycleReasonCode, tonic::Status> {
    match value {
        "runtime.cache.present" => Ok(RuntimeCacheLifecycleReasonCode::Present),
        "runtime.cache.missing" => Ok(RuntimeCacheLifecycleReasonCode::Missing),
        "runtime.cache.corrupt_manifest" => Ok(RuntimeCacheLifecycleReasonCode::CorruptManifest),
        "runtime.cache.orphan" => Ok(RuntimeCacheLifecycleReasonCode::Orphan),
        "runtime.cache.stale" => Ok(RuntimeCacheLifecycleReasonCode::Stale),
        "runtime.cache.checksum_verified" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumVerified),
        "runtime.cache.checksum_mismatch" => Ok(RuntimeCacheLifecycleReasonCode::ChecksumMismatch),
        "runtime.cache.cleanup_proposed" => Ok(RuntimeCacheLifecycleReasonCode::CleanupProposed),
        "runtime.cache.cleanup_applied" => Ok(RuntimeCacheLifecycleReasonCode::CleanupApplied),
        "runtime.cache.cleanup_rejected" => Ok(RuntimeCacheLifecycleReasonCode::CleanupRejected),
        "runtime.cache.cleanup_noop" => Ok(RuntimeCacheLifecycleReasonCode::CleanupNoop),
        _ => Err(tonic::Status::invalid_argument(
            "unsupported runtime cache reason code",
        )),
    }
}

pub(crate) fn dependency_declaration_from_request(
    request: InspectDependencyPreparationRequest,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    dependency_declaration_from_values(
        &request.manager,
        request.manifest_path_label,
        request.lockfile_path_label,
        request.dependency_root_label,
    )
}

pub(crate) fn dependency_declaration_from_values(
    manager: &str,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationDeclaration, tonic::Status> {
    let manager = match manager.trim().to_ascii_lowercase().as_str() {
        "npm" => DependencyManagerKind::Npm,
        "pip" => DependencyManagerKind::Pip,
        _ => {
            return Err(tonic::Status::invalid_argument(
                "unsupported dependency manager",
            ));
        }
    };
    Ok(DependencyPreparationDeclaration {
        manager,
        manifest_path_label,
        lockfile_path_label,
        dependency_root_label,
    })
}

pub(crate) fn parse_dependency_review_decision(
    decision: &str,
) -> Result<DependencyPreparationReviewDecision, tonic::Status> {
    match decision.trim().to_ascii_lowercase().as_str() {
        "approve" | "approved" => Ok(DependencyPreparationReviewDecision::Approved),
        "reject" | "rejected" => Ok(DependencyPreparationReviewDecision::Rejected),
        _ => Err(tonic::Status::invalid_argument(
            "dependency review decision must be approve or reject",
        )),
    }
}

pub(crate) fn map_dependency_preparation_snapshot(
    snapshot: zen_agent_domain::DependencyPreparationSnapshot,
) -> ProtoDependencyPreparationSnapshot {
    ProtoDependencyPreparationSnapshot {
        manager: snapshot.manager.as_str().to_owned(),
        state: snapshot.state.as_str().to_owned(),
        reason_code: snapshot.reason_code.as_str().to_owned(),
        manifest_path_label: snapshot.manifest_path_label,
        lockfile_path_label: snapshot.lockfile_path_label,
        dependency_root_label: snapshot.dependency_root_label,
        operator_hint: snapshot.operator_hint,
    }
}

pub(crate) fn map_dependency_preparation_proposal(
    proposal: DependencyPreparationProposal,
) -> DependencyPreparationProposalSnapshot {
    DependencyPreparationProposalSnapshot {
        proposal_id: proposal.proposal_id,
        manager: proposal.manager.as_str().to_owned(),
        state: proposal.state.as_str().to_owned(),
        reason_code: proposal.reason_code.as_str().to_owned(),
        command: Some(DependencyPreparationCommandPreviewSnapshot {
            executable: proposal.command_preview.executable,
            args: proposal.command_preview.args,
            working_dir_label: proposal.command_preview.working_dir_label,
        }),
        workspace_impact_summary: proposal.workspace_impact_summary,
        required_sandbox_capabilities: proposal.required_sandbox_capabilities,
        requires_approval: proposal.requires_approval,
        run_policy: proposal.run_policy.as_str().to_owned(),
        review_decision: proposal
            .review_decision
            .map(|decision| decision.as_str().to_owned()),
    }
}

