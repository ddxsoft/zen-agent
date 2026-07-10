use sha2::{Digest, Sha256};
use zen_agent_domain::{
    evaluate_skill_availability, SkillActionReasonCode, SkillAvailability,
    SkillAvailabilityEvaluationInput, SkillPackageFormat, SkillPackageScanVerdict,
    SkillPackageSourceKind, SkillReasonCode,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogScopeSnapshot {
    workspace_id: String,
    source_roots: Vec<SkillCatalogSourceScopeInput>,
    runtime_readiness_fingerprint: String,
}

impl SkillCatalogScopeSnapshot {
    pub fn new(
        workspace_id: impl Into<String>,
        source_roots: Vec<SkillCatalogSourceScopeInput>,
        runtime_readiness_fingerprint: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            source_roots,
            runtime_readiness_fingerprint: runtime_readiness_fingerprint.into(),
        }
    }

    pub fn to_metadata(&self) -> SkillCatalogScopeMetadata {
        SkillCatalogScopeMetadata {
            workspace_id: self.workspace_id.clone(),
            source_roots: self
                .source_roots
                .iter()
                .map(|source| SkillCatalogSourceIdentitySnapshot {
                    source_kind: source.source_kind.clone(),
                    root_label: source.root_label.clone(),
                    relative_package_path: None,
                })
                .collect(),
            readiness_revision: opaque_revision(&self.runtime_readiness_fingerprint),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogSourceScopeInput {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub root_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogScopeMetadata {
    pub workspace_id: String,
    pub source_roots: Vec<SkillCatalogSourceIdentitySnapshot>,
    pub readiness_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogSourceIdentitySnapshot {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogEntryIdentitySnapshot {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
    pub stable_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogDiagnosticsSummarySnapshot {
    pub posture: String,
    pub highest_severity: Option<String>,
    pub reason_codes: Vec<SkillReasonCode>,
    pub issue_count: u32,
    pub source_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogDiagnosticsSummaryInput {
    pub posture: String,
    pub highest_severity: Option<String>,
    pub reason_codes: Vec<SkillReasonCode>,
    pub issue_count: u32,
    pub source_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogReadinessSummarySnapshot {
    pub posture: String,
    pub missing_requirement_kinds: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogReadinessSummaryInput {
    pub posture: String,
    pub missing_requirement_kinds: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogEffectivenessSummarySnapshot {
    pub posture: String,
    pub usage_count: u32,
    pub success_count: u32,
    pub failure_count: u32,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEffectivenessSummaryInput {
    pub posture: String,
    pub usage_count: u32,
    pub success_count: u32,
    pub failure_count: u32,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkillCatalogEntrySnapshot {
    pub identity: SkillCatalogEntryIdentitySnapshot,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub format: SkillPackageFormat,
    pub runtime_state: String,
    pub scan_verdict: SkillPackageScanVerdict,
    pub is_attachable: bool,
    pub diagnostics: SkillCatalogDiagnosticsSummarySnapshot,
    pub readiness: SkillCatalogReadinessSummarySnapshot,
    pub effectiveness: SkillCatalogEffectivenessSummarySnapshot,
    pub availability: SkillAvailability,
    pub reason_codes: Vec<SkillReasonCode>,
    pub next_action: SkillActionReasonCode,
    pub shadowed_sources: Vec<SkillCatalogSourceIdentitySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEntrySnapshotInput {
    pub identity: SkillCatalogEntryIdentitySnapshot,
    pub display_name: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub format: SkillPackageFormat,
    pub runtime_state: String,
    pub scan_verdict: SkillPackageScanVerdict,
    pub is_attachable: bool,
    pub diagnostics: SkillCatalogDiagnosticsSummaryInput,
    pub readiness: SkillCatalogReadinessSummaryInput,
    pub effectiveness: SkillCatalogEffectivenessSummaryInput,
    pub availability_input: SkillAvailabilityEvaluationInput,
    pub shadowed_sources: Vec<SkillCatalogSourceIdentitySnapshot>,
}

pub fn build_skill_catalog_entry_snapshot(
    input: SkillCatalogEntrySnapshotInput,
) -> SkillCatalogEntrySnapshot {
    let availability = evaluate_skill_availability(input.availability_input);
    SkillCatalogEntrySnapshot {
        identity: input.identity,
        display_name: input.display_name,
        description: input.description,
        category: input.category,
        tags: input.tags,
        format: input.format,
        runtime_state: input.runtime_state,
        scan_verdict: input.scan_verdict,
        is_attachable: input.is_attachable,
        diagnostics: SkillCatalogDiagnosticsSummarySnapshot {
            posture: input.diagnostics.posture,
            highest_severity: input.diagnostics.highest_severity,
            reason_codes: input.diagnostics.reason_codes,
            issue_count: input.diagnostics.issue_count,
            source_categories: input.diagnostics.source_categories,
        },
        readiness: SkillCatalogReadinessSummarySnapshot {
            posture: input.readiness.posture,
            missing_requirement_kinds: input.readiness.missing_requirement_kinds,
            missing_requirement_names: input.readiness.missing_requirement_names,
            reason_codes: input.readiness.reason_codes,
        },
        effectiveness: SkillCatalogEffectivenessSummarySnapshot {
            posture: input.effectiveness.posture,
            usage_count: input.effectiveness.usage_count,
            success_count: input.effectiveness.success_count,
            failure_count: input.effectiveness.failure_count,
            reason_codes: input.effectiveness.reason_codes,
        },
        availability: availability.availability,
        reason_codes: availability.reason_codes,
        next_action: availability.next_action,
        shadowed_sources: input.shadowed_sources,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogProjection {
    pub scope: SkillCatalogScopeSnapshot,
    pub entries: Vec<SkillCatalogEntrySnapshot>,
}

fn opaque_revision(fingerprint: &str) -> String {
    let digest = Sha256::digest(fingerprint.as_bytes());
    format!("sha256:{digest:x}")
}
