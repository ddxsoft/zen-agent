use zen_agent_domain::{
    EcosystemReasonMapping, EcosystemRollbackPosture, EcosystemSourceSnapshot,
    EcosystemToolSnapshot, EcosystemToolVisibility, LocalEcosystemSnapshot,
};

use super::snapshot::{
    EcosystemSourceProjectionInput, EcosystemToolProjectionInput, LocalEcosystemBuildInput,
};

pub fn build_local_ecosystem_snapshot(input: LocalEcosystemBuildInput) -> LocalEcosystemSnapshot {
    let source_count = input.sources.len() as u32;
    let visible_tool_count = input.tools.iter().filter(|tool| tool.model_visible).count() as u32;
    let hidden_tool_count = input.tools.len() as u32 - visible_tool_count;
    let mcp_server_count = input
        .sources
        .iter()
        .filter(|source| source.source_kind.starts_with("mcp."))
        .count() as u32;
    let skill_package_count = input
        .sources
        .iter()
        .filter(|source| source.source_kind.starts_with("skill_package."))
        .count() as u32;
    let plugin_source_count = input
        .sources
        .iter()
        .filter(|source| source.source_kind == "plugin.local_executable")
        .count() as u32;

    let invalid_count = input
        .sources
        .iter()
        .filter(|source| matches!(source.state.as_str(), "invalid_config" | "invalid_manifest"))
        .count() as u32;
    let trust_blocked_count = count_sources_with_state(&input.sources, "trust_blocked");
    let credential_missing_count = count_sources_with_state(&input.sources, "credential_missing");
    let degraded_count = count_sources_with_state(&input.sources, "degraded");
    let conflicted_count = count_sources_with_state(&input.sources, "conflicted");

    let next_actions = input
        .sources
        .iter()
        .filter(|source| source_needs_action(source.state.as_str()))
        .map(|source| {
            source
                .next_action
                .clone()
                .unwrap_or_else(|| format!("Review local ecosystem source {}", source.source_id))
        })
        .collect::<Vec<_>>();

    let sources = input
        .sources
        .into_iter()
        .map(build_source_snapshot)
        .collect::<Vec<_>>();
    let tools = input
        .tools
        .into_iter()
        .map(build_tool_snapshot)
        .collect::<Vec<_>>();
    let ecosystem_ready = invalid_count == 0
        && trust_blocked_count == 0
        && credential_missing_count == 0
        && degraded_count == 0
        && conflicted_count == 0;

    LocalEcosystemSnapshot {
        ecosystem_ready,
        source_count,
        visible_tool_count,
        hidden_tool_count,
        mcp_server_count,
        skill_package_count,
        plugin_source_count,
        invalid_count,
        trust_blocked_count,
        credential_missing_count,
        degraded_count,
        conflicted_count,
        side_effects: "none".to_owned(),
        next_actions,
        sources,
        tools,
    }
}

fn build_source_snapshot(input: EcosystemSourceProjectionInput) -> EcosystemSourceSnapshot {
    let mapping = EcosystemReasonMapping::from_source_reason(input.reason_code);
    let next_actions = if source_needs_action(input.state.as_str()) {
        vec![input
            .next_action
            .clone()
            .unwrap_or_else(|| format!("Review local ecosystem source {}", input.source_id))]
    } else {
        Vec::new()
    };
    let rollback_posture = input
        .rollback_posture
        .unwrap_or_else(|| EcosystemRollbackPosture::EvidenceOnly.as_str().to_owned());

    EcosystemSourceSnapshot {
        source_id: input.source_id,
        display_name: input.display_name,
        source_kind: input.source_kind,
        state: input.state,
        reason_code: mapping.ecosystem_reason.as_str().to_owned(),
        original_reason_code: Some(mapping.original_reason_code),
        trust_state: input.trust_state,
        credential_refs: input.credential_refs,
        lifecycle_state: input.lifecycle_state,
        recoverable: input.recoverable,
        rollback_posture,
        latest_evidence: input.latest_evidence,
        next_actions,
    }
}

fn build_tool_snapshot(input: EcosystemToolProjectionInput) -> EcosystemToolSnapshot {
    let mapping = EcosystemReasonMapping::from_source_reason(input.reason_code);
    let visibility = if input.model_visible {
        EcosystemToolVisibility::Visible
    } else {
        EcosystemToolVisibility::Hidden
    };
    let next_actions = if input.model_visible {
        Vec::new()
    } else {
        vec![format!(
            "Review source {} before exposing tool {}",
            input.source_id, input.tool_name
        )]
    };

    EcosystemToolSnapshot {
        tool_name: input.tool_name,
        source_id: input.source_id,
        visibility: visibility.as_str().to_owned(),
        reason_code: mapping.ecosystem_reason.as_str().to_owned(),
        original_reason_code: Some(mapping.original_reason_code),
        requires_approval: input.requires_approval,
        required_sandbox_capabilities: input.required_sandbox_capabilities,
        next_actions,
    }
}

fn count_sources_with_state(sources: &[EcosystemSourceProjectionInput], state: &str) -> u32 {
    sources
        .iter()
        .filter(|source| source.state == state)
        .count() as u32
}

fn source_needs_action(state: &str) -> bool {
    matches!(
        state,
        "invalid_config"
            | "invalid_manifest"
            | "setup_needed"
            | "trust_blocked"
            | "credential_missing"
            | "sandbox_blocked"
            | "approval_required"
            | "catalog_hidden"
            | "degraded"
            | "conflicted"
    )
}
