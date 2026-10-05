use super::skill_attachment_evaluator::{
    derive_available_tool_names_and_toolsets, evaluate_skill_package_attachment,
    SkillAttachmentDecision, SkillAttachmentPolicy, SkillRuntimeEnvironmentSnapshot,
};
use zen_agent_domain::{SkillPackageDescriptor, SkillPackageScanVerdict, ToolSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillAdmissionPosture {
    Ready,
    Warn,
    Disabled,
    Blocked,
    Setup,
    Fallback,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAdmissionSnapshot {
    pub posture: SkillAdmissionPosture,
    pub reason_codes: Vec<String>,
    pub missing_names: Vec<String>,
    pub missing_kinds: Vec<String>,
    pub omitted_missing_names: usize,
    pub provenance: Option<String>,
    pub decision: SkillAttachmentDecision,
}

pub fn evaluate_skill_admission(
    package: &SkillPackageDescriptor,
    env: &SkillRuntimeEnvironmentSnapshot,
    policy: &SkillAttachmentPolicy,
) -> SkillAdmissionSnapshot {
    let mut decision = evaluate_skill_package_attachment(package.clone(), env, policy);
    if let SkillAttachmentDecision::Attach(attachment) = &decision {
        if super::skill_preview::project_skill_preview_budget(package).posture
            == zen_agent_domain::SkillAttachmentBudgetPosture::Blocked
        {
            decision = SkillAttachmentDecision::Skip(
                super::skill_attachment_evaluator::SkippedSkillAttachment {
                    skill_name: attachment.skill_name.clone(),
                    skill_version_id: attachment.skill_version_id.clone(),
                    source: attachment.source.clone(),
                    reason_code: "budget_blocked".to_owned(),
                    reason: "skill package exceeds its fixed context budget".to_owned(),
                },
            );
        }
    }
    let (posture, reason_codes) = match &decision {
        SkillAttachmentDecision::Attach(_)
            if package.scan.verdict == SkillPackageScanVerdict::Warn =>
        {
            (SkillAdmissionPosture::Warn, vec!["scan_warning".to_owned()])
        }
        SkillAttachmentDecision::Attach(_) => (SkillAdmissionPosture::Ready, vec![]),
        SkillAttachmentDecision::Skip(skipped) => {
            let posture = match skipped.reason_code.as_str() {
                "disabled" => SkillAdmissionPosture::Disabled,
                "blocked_scan" | "budget_blocked" => SkillAdmissionPosture::Blocked,
                "missing_required_toolset" | "missing_required_tool" | "setup_needed" => {
                    SkillAdmissionPosture::Setup
                }
                "fallback_toolset_available" | "fallback_tool_available" => {
                    SkillAdmissionPosture::Fallback
                }
                _ => SkillAdmissionPosture::Unavailable,
            };
            (posture, vec![skipped.reason_code.clone()])
        }
    };
    let mut missing_names = Vec::new();
    let mut missing_kinds = Vec::new();
    for (kind, required, available) in [
        (
            "tool",
            &package.conditions.requires_tools,
            &env.available_tools,
        ),
        (
            "toolset",
            &package.conditions.requires_toolsets,
            &env.available_toolsets,
        ),
        (
            "environment",
            &package.readiness.required_environment_variables,
            &env.configured_environment_variables,
        ),
        (
            "configuration",
            &package.readiness.required_config_keys,
            &env.configured_config_keys,
        ),
    ] {
        let missing = required
            .iter()
            .filter(|name| {
                !available
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case(name))
            })
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            missing_kinds.push(kind.to_owned());
            missing_names.extend(missing);
        }
    }
    missing_names.sort();
    missing_names.dedup();
    let omitted_missing_names = missing_names.len().saturating_sub(16);
    missing_names.truncate(16);
    for name in &mut missing_names {
        truncate_utf8(name, 1024);
    }
    let mut provenance = package.source.relative_package_path.clone();
    if let Some(value) = &mut provenance {
        truncate_utf8(value, 1024);
    }
    SkillAdmissionSnapshot {
        posture,
        reason_codes,
        missing_names,
        missing_kinds,
        omitted_missing_names,
        provenance,
        decision,
    }
}

pub(crate) fn model_candidate_allowed(decision: &SkillAttachmentDecision) -> bool {
    matches!(decision, SkillAttachmentDecision::Attach(_))
}

/// Names only: values never enter projections, hashes or evidence.
pub(crate) fn current_skill_environment(tools: &[ToolSpec]) -> SkillRuntimeEnvironmentSnapshot {
    let (mut available_tools, available_toolsets) = derive_available_tool_names_and_toolsets(tools);
    available_tools.sort();
    available_tools.dedup();
    let mut names = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    SkillRuntimeEnvironmentSnapshot {
        platform: std::env::consts::OS.to_owned(),
        available_tools,
        available_toolsets,
        configured_environment_variables: names,
        configured_config_keys: vec![],
    }
}

pub(crate) fn truncate_utf8(value: &mut String, limit: usize) {
    if value.len() > limit {
        let mut end = limit;
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
    }
}
