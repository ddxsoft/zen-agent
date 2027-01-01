pub(crate) use crate::extensions::skill_prompt_renderer::{
    render_available_skill_index, SkillIndexEntry,
};
use crate::session::workflow::skill_attachment::SkippedSkillAttachment;

pub(crate) const SKILL_STAGE_INACTIVE_REASON_CODE: &str = "skill.stage_inactive";

pub(crate) fn skill_stage_is_active(active_stage: Option<&str>, stages: &[String]) -> bool {
    match active_stage {
        None => true,
        Some(active_stage) => stages.is_empty() || stages.iter().any(|stage| stage == active_stage),
    }
}

pub(crate) fn stage_inactive_skipped(skill_name: &str, source: &str) -> SkippedSkillAttachment {
    SkippedSkillAttachment {
        skill_name: skill_name.to_owned(),
        skill_version_id: None,
        source: source.to_owned(),
        reason_code: SKILL_STAGE_INACTIVE_REASON_CODE.to_owned(),
        reason: "skill is not active in the current session stage".to_owned(),
    }
}

pub(crate) fn retain_packages_for_stage(
    packages: Vec<zen_agent_domain::SkillPackageDescriptor>,
    active_stage: Option<&str>,
) -> Vec<zen_agent_domain::SkillPackageDescriptor> {
    packages
        .into_iter()
        .filter(|package| skill_stage_is_active(active_stage, &package.conditions.stages))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::workflow::prompt_execution::PromptExecutionWorkflow;
    use crate::session::workflow::skill_attachment::ResolvedSkillAttachment;

    #[test]
    fn active_stage_filters_stage_scoped_skills_while_keeping_universal_skills_and_recording_skip()
    {
        let universal = ("universal", Vec::<String>::new());
        let planner = ("planner", vec!["planning".to_owned()]);
        let reviewer = ("reviewer", vec!["review".to_owned()]);
        let skills = [universal, planner, reviewer];

        let mut attached = Vec::new();
        let mut skipped = Vec::new();
        for (name, stages) in &skills {
            if skill_stage_is_active(Some("review"), stages) {
                attached.push(ResolvedSkillAttachment {
                    skill_name: (*name).to_owned(),
                    blocks: vec![zen_agent_domain::SkillContextBlock::new(*name, "body")],
                    skill_version_id: None,
                    source: "session_confirmed".to_owned(),
                    version: None,
                    provenance: None,
                    package_source_kind: None,
                    manifest_sha256: None,
                });
            } else {
                skipped.push(stage_inactive_skipped(name, "session_confirmed"));
            }
        }

        let attached_names = attached
            .iter()
            .map(|attachment| attachment.skill_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(attached_names, vec!["universal", "reviewer"]);
        assert_eq!(skipped.len(), 1);
        let payload = PromptExecutionWorkflow::skill_context_skipped_payload(
            "task-1".to_owned(),
            &skipped[0],
        );
        assert_eq!(payload.task_id, "task-1");
        assert_eq!(payload.skill_name, "planner");
        assert_eq!(payload.reason_code, "skill.stage_inactive");
        assert_eq!(payload.source.as_deref(), Some("session_confirmed"));

        let unscoped: Vec<_> = skills
            .iter()
            .filter(|(_, stages)| skill_stage_is_active(None, stages))
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(unscoped, vec!["universal", "planner", "reviewer"]);
    }

    #[test]
    fn stage_inactive_packages_are_filtered_from_skill_index_inputs() {
        use zen_agent_domain::{
            SkillPackageConditionSummary, SkillPackageDescriptor, SkillPackageFormat,
            SkillPackageMetadata, SkillPackageReadiness, SkillPackageScanReport,
            SkillPackageScanVerdict, SkillPackageSource, SkillPackageSourceKind,
        };

        let package = |name: &str, stages: Vec<String>| SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: name.to_owned(),
                description: "fixture".to_owned(),
                version: "1.0.0".to_owned(),
                category: "workflow".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                relative_package_path: Some(format!("skills/{name}")),
                manifest_sha256: None,
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary {
                stages,
                ..Default::default()
            },
            readiness: SkillPackageReadiness::default(),
            context_blocks: vec![],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        };

        let packages = vec![
            package("universal", vec![]),
            package("planner", vec!["planning".to_owned()]),
            package("reviewer", vec!["review".to_owned()]),
        ];
        let retained = retain_packages_for_stage(packages.clone(), Some("review"))
            .into_iter()
            .map(|item| item.metadata.name)
            .collect::<Vec<_>>();
        assert_eq!(retained, vec!["universal", "reviewer"]);
        assert_eq!(retain_packages_for_stage(packages, None).len(), 3);
    }
}
