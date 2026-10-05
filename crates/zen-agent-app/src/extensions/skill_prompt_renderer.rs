use zen_agent_domain::{SkillContextBlock, SkillPackageDescriptor};

const MAX_SKILL_INDEX_ENTRIES: usize = 16;
const MAX_SKILL_INDEX_DESCRIPTION_CHARS: usize = 160;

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
    let digest = format!("sha256:{:x}", Sha256::digest(rendered.as_bytes()));
    SkillAuthoringRenderProjection {
        rendered,
        digest,
        estimated_bytes,
        estimated_tokens: estimated_bytes.div_ceil(4),
        limit_bytes: MAX_SKILL_DRY_RUN_RENDERED_BYTES as u32,
        budget_posture: if estimated_bytes as usize > MAX_SKILL_DRY_RUN_RENDERED_BYTES {
            SkillAuthoringBudgetPosture::ExceedsLimit
        } else {
            SkillAuthoringBudgetPosture::WithinLimit
        },
    }
}
