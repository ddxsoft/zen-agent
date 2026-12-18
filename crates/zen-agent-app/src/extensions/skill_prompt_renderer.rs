use zen_agent_domain::SkillPackageDescriptor;
pub use zen_agent_domain::skill_render::*;

pub fn build_skill_index_entries(packages: Vec<SkillPackageDescriptor>) -> Vec<SkillIndexEntry> {
    build_skill_index_entries_with_admission(
        packages,
        &super::skill_admission::current_skill_environment(&[]),
        &super::skill_attachment_evaluator::SkillAttachmentPolicy::default(),
    )
}

pub(crate) fn build_skill_index_entries_with_admission(
    packages: Vec<SkillPackageDescriptor>,
    environment: &super::skill_attachment_evaluator::SkillRuntimeEnvironmentSnapshot,
    policy: &super::skill_attachment_evaluator::SkillAttachmentPolicy,
) -> Vec<SkillIndexEntry> {
    let mut entries = packages
        .into_iter()
        .filter_map(|package| {
            let admission =
                super::skill_admission::evaluate_skill_admission(&package, environment, policy);
            if !super::skill_admission::model_candidate_allowed(&admission.decision) {
                return None;
            }
            Some(SkillIndexEntry::from(&package))
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries.truncate(MAX_SKILL_INDEX_ENTRIES);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        SkillContextBlock, SkillLinkedFileDescriptor, SkillLinkedFileKind, SkillLinkedFileScanState,
        SkillPackageConditionSummary, SkillPackageFormat, SkillPackageMetadata,
        SkillPackageReadiness, SkillPackageScanReport, SkillPackageScanVerdict,
        SkillPackageSource, SkillPackageSourceKind,
    };

    fn test_skill_package(linked_files: Vec<SkillLinkedFileDescriptor>) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: "animation-cli".to_owned(),
                description: "Operate animation CLI safely.".to_owned(),
                version: "1.0.0".to_owned(),
                category: "cli".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                relative_package_path: Some(".zen-agent/skills/animation-cli".to_owned()),
                manifest_sha256: None,
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness::default(),
            context_blocks: vec![SkillContextBlock::new(
                "animation-cli",
                "Follow common CLI rules.",
            )],
            linked_files,
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    fn linked(
        relative_path: &str,
        kind: SkillLinkedFileKind,
        scan_state: SkillLinkedFileScanState,
    ) -> SkillLinkedFileDescriptor {
        SkillLinkedFileDescriptor {
            relative_path: relative_path.to_owned(),
            kind,
            size_bytes: 64,
            content_digest: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                .to_owned(),
            scan_state,
            reasons: vec![],
        }
    }

    #[test]
    fn render_skill_available_references_filters_non_allow_and_scripts() {
        let pkg = test_skill_package(vec![
            linked(
                "references/production.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "scripts/run.sh",
                SkillLinkedFileKind::Script,
                SkillLinkedFileScanState::Warn,
            ),
            linked(
                "references/bad.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Block,
            ),
            linked(
                "assets/logo.png",
                SkillLinkedFileKind::Asset,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "references/common.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "templates/brief.md",
                SkillLinkedFileKind::Template,
                SkillLinkedFileScanState::Allow,
            ),
        ]);

        let rendered = render_skill_reference_index(&pkg);
        assert_eq!(
            rendered,
            "Available references (read on demand via skill.read_reference):\n\
             - references/common.md\n\
             - references/production.md\n\
             - templates/brief.md\n"
        );
        assert!(!rendered.contains("scripts/run.sh"));
        assert!(!rendered.contains("references/bad.md"));
        assert!(!rendered.contains("assets/logo.png"));

        let empty_pkg = test_skill_package(vec![]);
        assert_eq!(render_skill_reference_index(&empty_pkg), "");

        let blocks = skill_context_blocks_with_references(&pkg);
        let full = render_skill_context(&blocks);
        assert!(full.contains("Follow common CLI rules."));
        assert!(full.contains("- references/common.md"));

        let without_tool = skill_context_blocks_for_tools(&pkg, false);
        assert_eq!(without_tool, pkg.context_blocks);
    }

    #[test]
    fn render_skill_reference_index_filters_control_chars_and_caps_at_64_entries() {
        let mut files = vec![
            linked(
                "references/evil\ninjected.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "references/back\\slash.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "references/../escape.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
        ];
        for i in 0..80 {
            files.push(linked(
                &format!("references/doc-{i:03}.md"),
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ));
        }
        let pkg = test_skill_package(files);
        let rendered = render_skill_reference_index(&pkg);
        assert!(!rendered.contains("injected.md"));
        assert!(!rendered.contains("back\\slash.md"));
        assert!(!rendered.contains("escape.md"));
        let entry_lines: Vec<_> = rendered
            .lines()
            .filter(|line| line.starts_with("- "))
            .collect();
        assert_eq!(entry_lines.len(), 64);
    }

    #[test]
    fn render_skill_reference_index_marks_required_references() {
        let mut pkg = test_skill_package(vec![
            linked(
                "references/common.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
            linked(
                "references/production.md",
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ),
        ]);
        pkg.readiness.required_references = vec!["references/common.md".to_owned()];
        let rendered = render_skill_reference_index(&pkg);
        assert!(rendered.contains("- references/common.md [required]\n"));
        assert!(rendered.contains("- references/production.md\n"));
        assert!(!rendered.contains("- references/production.md [required]"));
    }

    #[test]
    fn render_skill_reference_index_prioritizes_required_entries_before_cap() {
        let mut files = Vec::new();
        for i in 0..70 {
            files.push(linked(
                &format!("references/a-{i:03}.md"),
                SkillLinkedFileKind::Reference,
                SkillLinkedFileScanState::Allow,
            ));
        }
        files.push(linked(
            "references/zz-required.md",
            SkillLinkedFileKind::Reference,
            SkillLinkedFileScanState::Allow,
        ));
        let mut pkg = test_skill_package(files);
        pkg.readiness.required_references = vec!["references/zz-required.md".to_owned()];
        let rendered = render_skill_reference_index(&pkg);
        let entry_lines: Vec<_> = rendered
            .lines()
            .filter(|line| line.starts_with("- "))
            .collect();
        assert_eq!(entry_lines.len(), 64);
        assert!(entry_lines
            .iter()
            .any(|line| *line == "- references/zz-required.md [required]"));
    }
}
