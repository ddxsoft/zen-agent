use sha2::{Digest, Sha256};
use std::path::Path;
use time::OffsetDateTime;
use zen_agent_domain::{
    evaluate_skill_availability, SkillActionReasonCode, SkillAvailability,
    SkillAvailabilityEvaluationInput, SkillEffectivenessFeedbackSnapshot, SkillPackageFormat,
    SkillPackageScanVerdict, SkillPackageSourceKind, SkillReasonCode,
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
            workspace_id: sanitize_scope_metadata_text(&self.workspace_id),
            source_roots: self
                .source_roots
                .iter()
                .map(|source| SkillCatalogMetadataSourceRoot {
                    source_kind: source.source_kind.clone(),
                    root_label: sanitize_scope_metadata_text(&source.root_label),
                })
                .collect(),
            readiness_revision: opaque_revision(&self.runtime_readiness_fingerprint),
        }
    }

    pub fn opaque_fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hash_scope_part(&mut hasher, self.workspace_id.as_bytes());
        let mut roots = self.source_roots.clone();
        roots.sort_by(|left, right| {
            source_precedence(&left.source_kind)
                .cmp(&source_precedence(&right.source_kind))
                .then_with(|| left.root_label.cmp(&right.root_label))
                .then_with(|| left.root_fingerprint.cmp(&right.root_fingerprint))
        });
        for root in roots {
            hash_scope_part(&mut hasher, format!("{:?}", root.source_kind).as_bytes());
            hash_scope_part(&mut hasher, root.root_label.as_bytes());
            hash_scope_part(&mut hasher, root.root_fingerprint.as_bytes());
        }
        hash_scope_part(&mut hasher, self.runtime_readiness_fingerprint.as_bytes());
        format!("sha256:{:x}", hasher.finalize())
    }
}

fn hash_scope_part(hasher: &mut Sha256, value: &[u8]) {
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogSourceScopeInput {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub root_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogScopeMetadata {
    workspace_id: String,
    source_roots: Vec<SkillCatalogMetadataSourceRoot>,
    readiness_revision: String,
}
impl SkillCatalogScopeMetadata {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn source_roots(&self) -> &[SkillCatalogMetadataSourceRoot] {
        &self.source_roots
    }
    pub fn readiness_revision(&self) -> &str {
        &self.readiness_revision
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogMetadataSourceRoot {
    source_kind: SkillPackageSourceKind,
    root_label: String,
}
impl SkillCatalogMetadataSourceRoot {
    pub fn source_kind(&self) -> &SkillPackageSourceKind {
        &self.source_kind
    }
    pub fn root_label(&self) -> &str {
        &self.root_label
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogSourceIdentitySnapshot {
    source_kind: SkillPackageSourceKind,
    root_label: String,
    relative_package_path: Option<String>,
}
impl SkillCatalogSourceIdentitySnapshot {
    pub fn source_kind(&self) -> &SkillPackageSourceKind {
        &self.source_kind
    }
    pub fn root_label(&self) -> &str {
        &self.root_label
    }
    pub fn relative_package_path(&self) -> Option<&str> {
        self.relative_package_path.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogSourceIdentityInput {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEntryIdentitySnapshot {
    source_kind: SkillPackageSourceKind,
    root_label: String,
    relative_package_path: Option<String>,
    stable_name: String,
}
impl SkillCatalogEntryIdentitySnapshot {
    pub fn source_kind(&self) -> &SkillPackageSourceKind {
        &self.source_kind
    }
    pub fn root_label(&self) -> &str {
        &self.root_label
    }
    pub fn relative_package_path(&self) -> Option<&str> {
        self.relative_package_path.as_deref()
    }
    pub fn stable_name(&self) -> &str {
        &self.stable_name
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEntryIdentityInput {
    pub source_kind: SkillPackageSourceKind,
    pub root_label: String,
    pub relative_package_path: Option<String>,
    pub stable_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogDiagnosticsSummarySnapshot {
    posture: String,
    highest_severity: Option<String>,
    reason_codes: Vec<SkillReasonCode>,
    issue_count: u32,
    source_categories: Vec<String>,
}
impl SkillCatalogDiagnosticsSummarySnapshot {
    pub fn posture(&self) -> &str {
        &self.posture
    }
    pub fn highest_severity(&self) -> Option<&str> {
        self.highest_severity.as_deref()
    }
    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }
    pub fn issue_count(&self) -> u32 {
        self.issue_count
    }
    pub fn source_categories(&self) -> &[String] {
        &self.source_categories
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogDiagnosticsSummaryInput {
    pub posture: String,
    pub highest_severity: Option<String>,
    pub reason_codes: Vec<SkillReasonCode>,
    pub issue_count: u32,
    pub source_categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogReadinessSummarySnapshot {
    posture: String,
    missing_requirement_kinds: Vec<String>,
    missing_requirement_names: Vec<String>,
    reason_codes: Vec<SkillReasonCode>,
}
impl SkillCatalogReadinessSummarySnapshot {
    pub fn posture(&self) -> &str {
        &self.posture
    }
    pub fn missing_requirement_kinds(&self) -> &[String] {
        &self.missing_requirement_kinds
    }
    pub fn missing_requirement_names(&self) -> &[String] {
        &self.missing_requirement_names
    }
    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogReadinessSummaryInput {
    pub posture: String,
    pub missing_requirement_kinds: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEffectivenessSummarySnapshot {
    feedback: Option<SkillEffectivenessFeedbackSnapshot>,
    posture: String,
    usage_count: u32,
    success_count: u32,
    failure_count: u32,
    reason_codes: Vec<SkillReasonCode>,
}
impl SkillCatalogEffectivenessSummarySnapshot {
    pub fn feedback(&self) -> Option<&SkillEffectivenessFeedbackSnapshot> {
        self.feedback.as_ref()
    }
    pub(crate) fn set_feedback(&mut self, feedback: SkillEffectivenessFeedbackSnapshot) {
        self.feedback = Some(feedback);
    }
    pub(crate) fn set_unavailable(&mut self) {
        self.feedback = None;
        self.posture = "insufficient_data".to_owned();
        self.usage_count = 0;
        self.success_count = 0;
        self.failure_count = 0;
        self.reason_codes = vec![SkillReasonCode::EffectivenessInsufficientData];
    }
    pub fn posture(&self) -> &str {
        &self.posture
    }
    pub fn usage_count(&self) -> u32 {
        self.usage_count
    }
    pub fn success_count(&self) -> u32 {
        self.success_count
    }
    pub fn failure_count(&self) -> u32 {
        self.failure_count
    }
    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEffectivenessSummaryInput {
    pub feedback: Option<SkillEffectivenessFeedbackSnapshot>,
    pub posture: String,
    pub usage_count: u32,
    pub success_count: u32,
    pub failure_count: u32,
    pub reason_codes: Vec<SkillReasonCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogLifecycleSummarySnapshot {
    has_registry_entry: bool,
    has_active_version: bool,
    rollback_available: bool,
    readiness_posture: String,
}
impl SkillCatalogLifecycleSummarySnapshot {
    pub fn has_registry_entry(&self) -> bool {
        self.has_registry_entry
    }
    pub fn has_active_version(&self) -> bool {
        self.has_active_version
    }
    pub fn rollback_available(&self) -> bool {
        self.rollback_available
    }
    pub fn readiness_posture(&self) -> &str {
        &self.readiness_posture
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogLifecycleSummaryInput {
    pub has_registry_entry: bool,
    pub has_active_version: bool,
    pub rollback_available: bool,
    pub readiness_posture: String,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogEntrySnapshot {
    identity: SkillCatalogEntryIdentitySnapshot,
    display_name: String,
    description: String,
    category: String,
    tags: Vec<String>,
    format: SkillPackageFormat,
    runtime_state: String,
    scan_verdict: SkillPackageScanVerdict,
    is_attachable: bool,
    diagnostics: SkillCatalogDiagnosticsSummarySnapshot,
    readiness: SkillCatalogReadinessSummarySnapshot,
    effectiveness: SkillCatalogEffectivenessSummarySnapshot,
    lifecycle: SkillCatalogLifecycleSummarySnapshot,
    availability: SkillAvailability,
    reason_codes: Vec<SkillReasonCode>,
    next_action: SkillActionReasonCode,
    shadowed_sources: Vec<SkillCatalogSourceIdentitySnapshot>,
    human_summary: String,
}
impl SkillCatalogEntrySnapshot {
    pub fn identity(&self) -> &SkillCatalogEntryIdentitySnapshot {
        &self.identity
    }
    pub fn display_name(&self) -> &str {
        &self.display_name
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn category(&self) -> &str {
        &self.category
    }
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
    pub fn format(&self) -> &SkillPackageFormat {
        &self.format
    }
    pub fn runtime_state(&self) -> &str {
        &self.runtime_state
    }
    pub fn scan_verdict(&self) -> &SkillPackageScanVerdict {
        &self.scan_verdict
    }
    pub fn is_attachable(&self) -> bool {
        self.is_attachable
    }
    pub fn diagnostics(&self) -> &SkillCatalogDiagnosticsSummarySnapshot {
        &self.diagnostics
    }
    pub fn readiness(&self) -> &SkillCatalogReadinessSummarySnapshot {
        &self.readiness
    }
    pub fn effectiveness(&self) -> &SkillCatalogEffectivenessSummarySnapshot {
        &self.effectiveness
    }
    pub(crate) fn set_effectiveness_feedback(
        &mut self,
        feedback: SkillEffectivenessFeedbackSnapshot,
    ) {
        self.effectiveness.set_feedback(feedback);
    }
    pub(crate) fn set_effectiveness_unavailable(&mut self) {
        self.effectiveness.set_unavailable();
    }
    pub fn lifecycle(&self) -> &SkillCatalogLifecycleSummarySnapshot {
        &self.lifecycle
    }
    pub fn availability(&self) -> &SkillAvailability {
        &self.availability
    }
    pub fn reason_codes(&self) -> &[SkillReasonCode] {
        &self.reason_codes
    }
    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }
    pub fn shadowed_sources(&self) -> &[SkillCatalogSourceIdentitySnapshot] {
        &self.shadowed_sources
    }
    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogEntrySnapshotInput {
    pub identity: SkillCatalogEntryIdentityInput,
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
    pub lifecycle: SkillCatalogLifecycleSummaryInput,
    pub availability_input: SkillAvailabilityEvaluationInput,
    pub shadowed_sources: Vec<SkillCatalogSourceIdentityInput>,
    pub human_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillCatalogSnapshotSafetyError {
    field: &'static str,
}
impl SkillCatalogSnapshotSafetyError {
    pub fn field(&self) -> &'static str {
        self.field
    }
}

pub fn build_skill_catalog_entry_snapshot(
    input: SkillCatalogEntrySnapshotInput,
) -> Result<SkillCatalogEntrySnapshot, SkillCatalogSnapshotSafetyError> {
    validate_entry_snapshot_input(&input)?;
    let availability = evaluate_skill_availability(input.availability_input);
    Ok(SkillCatalogEntrySnapshot {
        identity: SkillCatalogEntryIdentitySnapshot {
            source_kind: input.identity.source_kind,
            root_label: input.identity.root_label,
            relative_package_path: input.identity.relative_package_path,
            stable_name: input.identity.stable_name,
        },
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
            feedback: input.effectiveness.feedback,
            posture: input.effectiveness.posture,
            usage_count: input.effectiveness.usage_count,
            success_count: input.effectiveness.success_count,
            failure_count: input.effectiveness.failure_count,
            reason_codes: input.effectiveness.reason_codes,
        },
        lifecycle: SkillCatalogLifecycleSummarySnapshot {
            has_registry_entry: input.lifecycle.has_registry_entry,
            has_active_version: input.lifecycle.has_active_version,
            rollback_available: input.lifecycle.rollback_available,
            readiness_posture: input.lifecycle.readiness_posture,
        },
        availability: availability.availability,
        reason_codes: availability.reason_codes,
        next_action: availability.next_action,
        shadowed_sources: input
            .shadowed_sources
            .into_iter()
            .map(|source| SkillCatalogSourceIdentitySnapshot {
                source_kind: source.source_kind,
                root_label: source.root_label,
                relative_package_path: source.relative_package_path,
            })
            .collect(),
        human_summary: input.human_summary,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogProjection {
    scope: SkillCatalogScopeSnapshot,
    entries: Vec<SkillCatalogEntrySnapshot>,
    generated_at: OffsetDateTime,
}
impl SkillCatalogProjection {
    pub fn new(
        scope: SkillCatalogScopeSnapshot,
        mut entries: Vec<SkillCatalogEntrySnapshot>,
        generated_at: OffsetDateTime,
    ) -> Self {
        sort_skill_catalog_entries(&mut entries);
        Self {
            scope,
            entries,
            generated_at,
        }
    }
    pub fn scope(&self) -> &SkillCatalogScopeSnapshot {
        &self.scope
    }
    pub fn entries(&self) -> &[SkillCatalogEntrySnapshot] {
        &self.entries
    }
    pub(crate) fn entries_mut(&mut self) -> &mut [SkillCatalogEntrySnapshot] {
        &mut self.entries
    }
    pub fn generated_at(&self) -> OffsetDateTime {
        self.generated_at
    }
}

pub fn sort_skill_catalog_entries(entries: &mut [SkillCatalogEntrySnapshot]) {
    entries.sort_by(|left, right| {
        left.identity
            .stable_name
            .cmp(&right.identity.stable_name)
            .then_with(|| {
                source_precedence(&left.identity.source_kind)
                    .cmp(&source_precedence(&right.identity.source_kind))
            })
            .then_with(|| left.identity.root_label.cmp(&right.identity.root_label))
            .then_with(|| {
                left.identity
                    .relative_package_path
                    .cmp(&right.identity.relative_package_path)
            })
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogExplainSnapshot {
    scope: SkillCatalogScopeSnapshot,
    generated_at: OffsetDateTime,
    entry: SkillCatalogEntrySnapshot,
}
impl SkillCatalogExplainSnapshot {
    pub fn new(
        scope: SkillCatalogScopeSnapshot,
        generated_at: OffsetDateTime,
        entry: SkillCatalogEntrySnapshot,
    ) -> Self {
        Self {
            scope,
            generated_at,
            entry,
        }
    }
    pub fn scope(&self) -> &SkillCatalogScopeSnapshot {
        &self.scope
    }
    pub fn generated_at(&self) -> OffsetDateTime {
        self.generated_at
    }
    pub fn entry(&self) -> &SkillCatalogEntrySnapshot {
        &self.entry
    }
}
pub fn build_skill_catalog_projection(
    scope: SkillCatalogScopeSnapshot,
    entries: Vec<SkillCatalogEntrySnapshot>,
    generated_at: OffsetDateTime,
) -> SkillCatalogProjection {
    SkillCatalogProjection::new(scope, entries, generated_at)
}

fn source_precedence(source_kind: &SkillPackageSourceKind) -> u8 {
    match source_kind {
        SkillPackageSourceKind::Workspace => 0,
        SkillPackageSourceKind::Profile => 1,
        SkillPackageSourceKind::Static => 2,
    }
}

fn validate_entry_snapshot_input(
    input: &SkillCatalogEntrySnapshotInput,
) -> Result<(), SkillCatalogSnapshotSafetyError> {
    if matches!(input.scan_verdict, SkillPackageScanVerdict::Block)
        != input.availability_input.scan_blocked
    {
        return Err(SkillCatalogSnapshotSafetyError {
            field: "scan verdict",
        });
    }
    if (!input.shadowed_sources.is_empty() && !input.availability_input.source_shadowed)
        || (input.shadowed_sources.is_empty() && input.availability_input.source_shadowed)
    {
        return Err(SkillCatalogSnapshotSafetyError {
            field: "shadowed sources",
        });
    }
    validate_text("identity root label", &input.identity.root_label)?;
    validate_optional_text(
        "relative package path",
        input.identity.relative_package_path.as_deref(),
    )?;
    validate_text("stable name", &input.identity.stable_name)?;
    validate_text("display name", &input.display_name)?;
    validate_text("description", &input.description)?;
    validate_text("category", &input.category)?;
    validate_texts("tag", &input.tags)?;
    validate_text("runtime state", &input.runtime_state)?;
    validate_text("diagnostics posture", &input.diagnostics.posture)?;
    validate_optional_text(
        "diagnostics highest severity",
        input.diagnostics.highest_severity.as_deref(),
    )?;
    validate_texts(
        "diagnostics source category",
        &input.diagnostics.source_categories,
    )?;
    validate_reason_codes("diagnostics reason code", &input.diagnostics.reason_codes)?;
    validate_text("readiness posture", &input.readiness.posture)?;
    validate_texts(
        "readiness missing requirement kind",
        &input.readiness.missing_requirement_kinds,
    )?;
    validate_texts(
        "readiness missing requirement name",
        &input.readiness.missing_requirement_names,
    )?;
    validate_reason_codes("readiness reason code", &input.readiness.reason_codes)?;
    validate_text("effectiveness posture", &input.effectiveness.posture)?;
    validate_reason_codes(
        "effectiveness reason code",
        &input.effectiveness.reason_codes,
    )?;
    validate_text(
        "lifecycle readiness posture",
        &input.lifecycle.readiness_posture,
    )?;
    validate_text("human summary", &input.human_summary)?;
    for source in &input.shadowed_sources {
        validate_text("shadowed source root label", &source.root_label)?;
        validate_optional_text(
            "shadowed source relative package path",
            source.relative_package_path.as_deref(),
        )?;
    }
    Ok(())
}
fn validate_optional_text(
    field: &'static str,
    value: Option<&str>,
) -> Result<(), SkillCatalogSnapshotSafetyError> {
    if let Some(value) = value {
        validate_text(field, value)?;
    }
    Ok(())
}
fn validate_texts(
    field: &'static str,
    values: &[String],
) -> Result<(), SkillCatalogSnapshotSafetyError> {
    for value in values {
        validate_text(field, value)?;
    }
    Ok(())
}
fn validate_reason_codes(
    field: &'static str,
    reason_codes: &[SkillReasonCode],
) -> Result<(), SkillCatalogSnapshotSafetyError> {
    for reason_code in reason_codes {
        if let SkillReasonCode::Unknown(raw_reason) = reason_code {
            if !raw_reason.starts_with("skill.catalog.")
                || contains_forbidden_snapshot_content(raw_reason)
            {
                return Err(SkillCatalogSnapshotSafetyError { field });
            }
        }
    }
    Ok(())
}
fn validate_text(field: &'static str, value: &str) -> Result<(), SkillCatalogSnapshotSafetyError> {
    if contains_forbidden_snapshot_content(value) {
        return Err(SkillCatalogSnapshotSafetyError { field });
    }
    Ok(())
}
fn sanitize_scope_metadata_text(value: &str) -> String {
    if contains_forbidden_snapshot_content(value) {
        "[redacted]".to_owned()
    } else {
        value.to_owned()
    }
}
fn contains_forbidden_snapshot_content(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let normalized: String = lower
        .bytes()
        .filter(|byte| byte.is_ascii_alphanumeric())
        .map(char::from)
        .collect();
    is_absolute_path_lexically(value)
        || contains_embedded_absolute_path(value)
        || looks_like_evidence_or_diagnostic_payload(value)
        || looks_like_secret_assignment_or_literal(&lower)
        || ["linkedfile", "rawprompt", "tooloutput", "cachekey"]
            .iter()
            .any(|marker| normalized.contains(marker))
}

fn looks_like_secret_assignment_or_literal(lower: &str) -> bool {
    if [
        "bearer ",
        "sk-",
        "ghp_",
        "github_pat_",
        "akia",
        "-----begin ",
    ]
    .iter()
    .any(|prefix| lower.contains(prefix))
    {
        return true;
    }
    for key in [
        "token",
        "secret",
        "password",
        "credential",
        "api_key",
        "apikey",
    ] {
        let mut rest = lower;
        while let Some(pos) = rest.find(key) {
            let after = &rest[pos + key.len()..];
            let trimmed = after.trim_start_matches([' ', '\t']);
            if let Some(val_part) = trimmed.strip_prefix('=').or_else(|| trimmed.strip_prefix(':'))
            {
                if !val_part.trim().is_empty() {
                    return true;
                }
            }
            rest = after;
        }
    }
    false
}

fn contains_embedded_absolute_path(value: &str) -> bool {
    value.contains("\\\\")
        || value.to_ascii_lowercase().contains("file:///")
        || value.as_bytes().windows(3).any(|window| {
            matches!(window, [drive, b':', separator] if drive.is_ascii_alphabetic() && matches!(separator, b'\\' | b'/'))
        })
        || value.as_bytes().windows(2).enumerate().any(|(index, window)| {
            if !matches!(window, [b'/', next] if next.is_ascii_alphanumeric()) {
                return false;
            }
            let at_boundary = index == 0
                || matches!(
                    value.as_bytes()[index - 1],
                    b' ' | b'\t' | b'\n' | b'\r' | b':' | b'=' | b'(' | b'[' | b'{' | b'\'' | b'"'
                );
            if !at_boundary {
                return false;
            }
            // Require at least two path segments (e.g. /var/log, /etc/passwd) so single-segment
            // slash commands like `/skill` or `/help` are not misclassified as filesystem paths.
            let token_end = value[index..]
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}' | '\'' | '"' | ',' | ';'))
                .map(|offset| index + offset)
                .unwrap_or(value.len());
            let token = &value[index..token_end];
            token[1..].contains('/')
        })
}
fn looks_like_evidence_or_diagnostic_payload(value: &str) -> bool {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    (trimmed.starts_with('{')
        && trimmed.ends_with('}')
        && ["\"diagnostic\"", "\"evidence\"", "\"payload\""]
            .iter()
            .any(|marker| lower.contains(marker)))
        || lower.contains("raw evidence")
        || lower.contains("authorization: bearer ")
}
fn is_absolute_path_lexically(value: &str) -> bool {
    Path::new(value).is_absolute()
        || value.starts_with("\\\\")
        || matches!(value.as_bytes(), [drive, b':', separator, ..] if drive.is_ascii_alphabetic() && matches!(separator, b'\\' | b'/'))
}
fn opaque_revision(fingerprint: &str) -> String {
    let digest = Sha256::digest(fingerprint.as_bytes());
    format!("sha256:{digest:x}")
}
