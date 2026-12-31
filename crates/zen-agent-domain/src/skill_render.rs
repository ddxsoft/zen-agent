use crate::SkillAuthoringBudgetPosture;
use crate::{
    SkillContextBlock, SkillLinkedFileKind, SkillLinkedFileScanState, SkillPackageDescriptor,
};
use sha2::{Digest, Sha256};

pub const MAX_SKILL_INDEX_ENTRIES: usize = 16;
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

impl From<&SkillPackageDescriptor> for SkillIndexEntry {
    fn from(package: &SkillPackageDescriptor) -> Self {
        Self {
            name: package.metadata.name.clone(),
            description: package.metadata.description.clone(),
            source: package.source.root_label.clone(),
            category: package.metadata.category.clone(),
            scan_verdict: format!("{:?}", package.scan.verdict),
            readiness_state: if package.scan.verdict == crate::SkillPackageScanVerdict::Warn {
                "warnings"
            } else {
                "ready"
            }
            .to_owned(),
            is_attachable: package.is_attachable,
        }
    }
}

pub const LOADED_SKILL_BLOCKS_HEADER: &str = "\n\nLoaded skill blocks:\n";

pub fn render_skill_context(blocks: &[SkillContextBlock]) -> String {
    if blocks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from(LOADED_SKILL_BLOCKS_HEADER);
    for block in blocks {
        rendered.push_str(&format!("- {}: {}\n", block.title, block.content));
    }
    rendered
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
                && crate::is_valid_skill_reference_path(&file.relative_path)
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
    let mut rendered =
        String::from("Available references (read on demand via skill.read_reference):\n");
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
