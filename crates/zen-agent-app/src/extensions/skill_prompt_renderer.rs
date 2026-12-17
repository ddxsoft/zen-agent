use zen_agent_domain::{
    SkillContextBlock, SkillLinkedFileKind, SkillLinkedFileScanState, SkillPackageDescriptor,
};

const MAX_SKILL_INDEX_ENTRIES: usize = 16;
const MAX_SKILL_INDEX_DESCRIPTION_CHARS: usize = 160;
const MAX_SKILL_REFERENCE_INDEX_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillIndexEntry {
    pub name: String,
    pub description: String,
    pub source: String,
    pub category: String,
    pub scan_verdict: String,
    pub readiness_state: String,
    pub is_attachable: bool,
}

pub fn render_skill_context(blocks: &[SkillContextBlock]) -> String {
    if blocks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nLoaded skill blocks:\n");
    for block in blocks {
        rendered.push_str(&format!("- {}: {}\n", block.title, block.content));
    }
    rendered
}

fn is_safe_reference_index_path(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(char::is_control)
        && !path.contains('\\')
        && !path.contains(':')
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
}

pub fn render_skill_reference_index(package: &SkillPackageDescriptor) -> String {
    let mut paths: Vec<&str> = package
        .linked_files
        .iter()
        .filter(|file| {
            file.scan_state == SkillLinkedFileScanState::Allow
                && matches!(
                    file.kind,
                    SkillLinkedFileKind::Reference | SkillLinkedFileKind::Template
                )
                && is_safe_reference_index_path(&file.relative_path)
        })
        .map(|file| file.relative_path.as_str())
        .collect();
    let is_required = |path: &str| {
        package
            .readiness
            .required_references
            .iter()
            .any(|required| required == path)
    };
    paths.sort_unstable_by(|left, right| {
        is_required(right)
            .cmp(&is_required(left))
            .then_with(|| left.cmp(right))
    });
    paths.dedup();
    paths.truncate(MAX_SKILL_REFERENCE_INDEX_ENTRIES);
    if paths.is_empty() {
        return String::new();
    }
    let mut rendered = String::from("Available references (read on demand via skill.read_reference):\n");
    for path in paths {
        rendered.push_str("- ");
        rendered.push_str(path);
        if is_required(path) {
            rendered.push_str(" [required]");
        }
        rendered.push('\n');
    }
    rendered
}

pub fn skill_context_blocks_for_tools(
    package: &SkillPackageDescriptor,
    read_reference_available: bool,
) -> Vec<SkillContextBlock> {
    if read_reference_available {
        skill_context_blocks_with_references(package)
    } else {
        package.context_blocks.clone()
    }
}

pub fn skill_context_blocks_with_references(
    package: &SkillPackageDescriptor,
) -> Vec<SkillContextBlock> {
    let mut blocks = package.context_blocks.clone();
    let ref_index = render_skill_reference_index(package);
    if !ref_index.is_empty() {
        if let Some(last) = blocks.last_mut() {
            if !last.content.trim().is_empty() {
                last.content.push_str("\n\n");
            }
            last.content.push_str(&ref_index);
        } else {
            blocks.push(SkillContextBlock::new(
                format!("{} references", package.metadata.name),
                ref_index,
            ));
        }
    }
    blocks
}

pub fn render_available_skill_index(entries: &[SkillIndexEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nAvailable local skills:\n");
    for entry in entries.iter().take(MAX_SKILL_INDEX_ENTRIES) {
        rendered.push_str(&format!(
            "- {} [source={} category={} scan={} readiness={} attachable={}]: {}\n",
            entry.name,
            entry.source,
            entry.category,
            entry.scan_verdict,
            entry.readiness_state,
            entry.is_attachable,
            truncate_description(&entry.description)
        ));
    }
    rendered
}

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
            Some(SkillIndexEntry {
                name: package.metadata.name,
                description: package.metadata.description,
                source: package.source.root_label,
                category: package.metadata.category,
                scan_verdict: format!("{:?}", package.scan.verdict),
                readiness_state: if admission.posture
                    == super::skill_admission::SkillAdmissionPosture::Warn
                {
                    "warnings"
                } else {
                    "ready"
                }
                .to_owned(),
                is_attachable: true,
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries.truncate(MAX_SKILL_INDEX_ENTRIES);
    entries
}

fn truncate_description(description: &str) -> String {
    let mut chars = description.chars();
    let truncated: String = chars
        .by_ref()
        .take(MAX_SKILL_INDEX_DESCRIPTION_CHARS)
        .collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}
use sha2::{Digest, Sha256};
use zen_agent_domain::SkillAuthoringBudgetPosture;

pub const MAX_SKILL_DRY_RUN_RENDERED_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringRenderProjection {
    pub rendered: String,
    pub digest: String,
    pub estimated_bytes: u32,
    pub estimated_tokens: u32,
    pub limit_bytes: u32,
    pub budget_posture: SkillAuthoringBudgetPosture,
}

/// CJK-aware prompt token estimator: keeps ASCII at ~4 chars/token (exact legacy parity)
/// while pricing non-ASCII / CJK characters at ~1.25 tokens/char instead of 0.25 tokens/char.
pub fn estimate_prompt_tokens_cjk_aware(text: &str) -> u32 {
    let mut ascii_chars: u64 = 0;
    let mut non_ascii_chars: u64 = 0;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    let ascii_tokens = ascii_chars.div_ceil(4);
    let non_ascii_tokens = non_ascii_chars.saturating_mul(5).div_ceil(4);
    ascii_tokens
        .saturating_add(non_ascii_tokens)
        .min(u64::from(u32::MAX)) as u32
}

pub fn project_skill_authoring_render(
    blocks: &[SkillContextBlock],
    index: &[SkillIndexEntry],
) -> SkillAuthoringRenderProjection {
    let rendered = format!(
        "{}{}",
        render_skill_context(blocks),
        render_available_skill_index(index)
    );
    let estimated_bytes = rendered.len() as u32;
    let estimated_tokens = estimate_prompt_tokens_cjk_aware(&rendered);
    let digest = format!("sha256:{:x}", Sha256::digest(rendered.as_bytes()));
    SkillAuthoringRenderProjection {
        rendered,
        digest,
        estimated_bytes,
        estimated_tokens,
        limit_bytes: MAX_SKILL_DRY_RUN_RENDERED_BYTES as u32,
        budget_posture: if estimated_bytes as usize > MAX_SKILL_DRY_RUN_RENDERED_BYTES {
            SkillAuthoringBudgetPosture::ExceedsLimit
        } else {
            SkillAuthoringBudgetPosture::WithinLimit
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        SkillLinkedFileDescriptor, SkillLinkedFileKind, SkillLinkedFileScanState,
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
