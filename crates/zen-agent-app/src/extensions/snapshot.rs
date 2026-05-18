#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySnapshot {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub name: String,
    pub description: String,
    pub allowed_rpcs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSnapshot {
    pub name: String,
    pub description: String,
    pub context_titles: Vec<String>,
    pub source: String,
    pub format: String,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub linked_file_count: u32,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageStateSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageLinkedFileSnapshot {
    pub relative_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub scan_state: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageSummarySnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub scan_verdict: String,
    pub is_attachable: bool,
    pub readiness_state: String,
    pub linked_file_count: u32,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageInspectSnapshot {
    pub name: String,
    pub description: String,
    pub version: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub format: String,
    pub runtime_state: String,
    pub disabled_reason: Option<String>,
    pub platforms: Vec<String>,
    pub requires_toolsets: Vec<String>,
    pub fallback_for_toolsets: Vec<String>,
    pub requires_tools: Vec<String>,
    pub fallback_for_tools: Vec<String>,
    pub required_environment_variables: Vec<String>,
    pub required_config_keys: Vec<String>,
    pub scan_verdict: String,
    pub scan_reasons: Vec<String>,
    pub is_attachable: bool,
    pub linked_files: Vec<SkillPackageLinkedFileSnapshot>,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageFileViewSnapshot {
    pub skill_name: String,
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageExplanationSnapshot {
    pub skill_name: String,
    pub runtime_state: String,
    pub attach_decision: String,
    pub reason_code: String,
    pub reason: String,
    pub scan_verdict: String,
    pub disabled_reason: Option<String>,
    pub latest_evidence_kind: Option<String>,
    pub latest_evidence_reason_code: Option<String>,
    pub latest_evidence_reason: Option<String>,
}
