use std::{fmt, path::Component};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    LocalExecutableSourceSnapshot, RuntimeEventKind, SessionId, SessionSkillIdentityValue,
    SessionSkillName, SessionSkillReasonCode, SessionSkillSourceKind, SkillAttachmentBudgetPosture,
    SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity, SkillAttachmentProposalId,
    SkillAttachmentProposalStatus, SkillAuthoringBudgetPosture, SkillLinkedFileKind,
    SkillLinkedFileScanState, SkillPackageDescriptor, SkillPackageScanVerdict,
    SkillPackageSourceKind,
};

use super::{
    catalog_snapshot::SkillCatalogEntrySnapshot,
    skill_attachment_evaluator::SkillAttachmentDecision,
    skill_prompt_renderer::project_skill_authoring_render,
};

pub const MAX_SKILL_PREVIEW_INTENT_BYTES: usize = 1024;
pub const MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES: usize = 16 * 1024;
pub const MAX_SKILL_PREVIEW_LINKED_FILES: usize = 64;
pub const MAX_SKILL_PREVIEW_REQUIREMENTS: usize = 64;
pub const MAX_SKILL_PREVIEW_DIAGNOSTICS: usize = 16;
pub const MAX_SKILL_PREVIEW_TEXT_BYTES: usize = 1024;
pub const MAX_SKILL_PREVIEW_RELATIVE_PATH_BYTES: usize = 512;
pub const MAX_SKILL_PREVIEW_TAGS: usize = 32;
pub const MAX_SKILL_PREVIEW_TAG_BYTES: usize = 128;
const SKILL_ATTACHMENT_POLICY_VERSION: &str = "v0.17.0-m3";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkillRecommendationRequest {
    pub session_id: SessionId,
    pub query_text: String,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDiscoveryEvidenceRecord {
    pub event_kind: RuntimeEventKind,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRecommendationExecution {
    pub snapshot: super::skill_recommendation::SkillRecommendationSnapshot,
    pub evidence: Vec<SkillDiscoveryEvidenceRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPreviewExecution {
    pub session_id: SessionId,
    pub snapshot: SkillPreviewSnapshot,
    pub evidence: Vec<SkillDiscoveryEvidenceRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillPreviewServiceErrorKind {
    InvalidArgument,
    NotFound,
    ScopeMismatch,
    Unavailable,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPreviewServiceError {
    kind: SkillPreviewServiceErrorKind,
    reason_code: &'static str,
}

impl SkillPreviewServiceError {
    pub(crate) fn new(kind: SkillPreviewServiceErrorKind, reason_code: &'static str) -> Self {
        Self { kind, reason_code }
    }

    pub fn kind(&self) -> SkillPreviewServiceErrorKind {
        self.kind
    }

    pub fn reason_code(&self) -> &'static str {
        self.reason_code
    }
}

impl fmt::Display for SkillPreviewServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason_code)
    }
}

impl std::error::Error for SkillPreviewServiceError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillPreviewBuildError {
    InvalidRequest(String),
    UnsafeProjection(String),
}

impl fmt::Display for SkillPreviewBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(reason) => {
                write!(formatter, "invalid skill preview request: {reason}")
            }
            Self::UnsafeProjection(reason) => {
                write!(formatter, "unsafe skill preview projection: {reason}")
            }
        }
    }
}

impl std::error::Error for SkillPreviewBuildError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSkillForSessionRequest {
    pub session_id: String,
    pub skill_name: String,
    pub intent_summary: Option<String>,
}

impl PreviewSkillForSessionRequest {
    pub fn validate(
        self,
    ) -> Result<ValidatedPreviewSkillForSessionRequest, SkillPreviewBuildError> {
        let session_id = Uuid::parse_str(self.session_id.trim())
            .map(SessionId)
            .map_err(|_| {
                SkillPreviewBuildError::InvalidRequest("session_id must be a UUID".to_owned())
            })?;
        let skill_name = SessionSkillName::new(self.skill_name).map_err(|_| {
            SkillPreviewBuildError::InvalidRequest("skill_name is invalid".to_owned())
        })?;
        let intent_summary = match self.intent_summary {
            Some(value) => {
                let value = value.trim().to_owned();
                validate_visible_text(
                    &value,
                    "intent_summary",
                    MAX_SKILL_PREVIEW_INTENT_BYTES,
                    false,
                )?;
                Some(value)
            }
            None => None,
        };
        Ok(ValidatedPreviewSkillForSessionRequest {
            session_id,
            skill_name,
            intent_summary,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPreviewSkillForSessionRequest {
    session_id: SessionId,
    skill_name: SessionSkillName,
    intent_summary: Option<String>,
}

impl ValidatedPreviewSkillForSessionRequest {
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }
    pub fn skill_name(&self) -> &SessionSkillName {
        &self.skill_name
    }
    pub fn intent_summary(&self) -> Option<&str> {
        self.intent_summary.as_deref()
    }
}

macro_rules! preview_string_enum {
    ($name:ident { $($variant:ident => $value:literal,)+ }) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $name { $($variant,)+ Unknown(String) }
        impl $name {
            pub fn as_str(&self) -> &str {
                match self { $(Self::$variant => $value,)+ Self::Unknown(value) => value }
            }
        }
        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where S: serde::Serializer { serializer.serialize_str(self.as_str()) }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where D: serde::Deserializer<'de> {
                let value = String::deserialize(deserializer)?;
                Ok(match value.as_str() { $($value => Self::$variant,)+ _ => Self::Unknown(value) })
            }
        }
    };
}

preview_string_enum!(SkillPreviewPosture {
    Ready => "ready",
    Warn => "warn",
    SetupRequired => "setup_required",
    Blocked => "blocked",
    BudgetBlocked => "budget_blocked",
    Degraded => "degraded",
});

preview_string_enum!(SkillPreviewNextAction {
    Confirm => "confirm",
    CompleteSetup => "complete_setup",
    Inspect => "inspect",
    Retry => "retry",
    None => "none",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewContentIdentity {
    identity_version: u32,
    stable_skill_name: String,
    source_kind: String,
    source_root_identity: String,
    package_version: Option<String>,
    lifecycle_version_id: Option<String>,
    content_hash: String,
    catalog_scope_fingerprint: String,
    attachment_decision_digest: String,
}

impl SkillPreviewContentIdentity {
    pub fn identity_version(&self) -> u32 {
        self.identity_version
    }
    pub fn stable_skill_name(&self) -> &str {
        &self.stable_skill_name
    }
    pub fn source_kind(&self) -> &str {
        &self.source_kind
    }
    pub fn source_root_identity(&self) -> &str {
        &self.source_root_identity
    }
    pub fn package_version(&self) -> Option<&str> {
        self.package_version.as_deref()
    }
    pub fn lifecycle_version_id(&self) -> Option<&str> {
        self.lifecycle_version_id.as_deref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn catalog_scope_fingerprint(&self) -> &str {
        &self.catalog_scope_fingerprint
    }
    pub fn attachment_decision_digest(&self) -> &str {
        &self.attachment_decision_digest
    }

    pub fn proposal_identity(
        &self,
    ) -> Result<SkillAttachmentContentIdentity, SkillPreviewBuildError> {
        Ok(SkillAttachmentContentIdentity {
            identity_version: self.identity_version,
            stable_skill_name: SessionSkillName::new(self.stable_skill_name.clone())
                .map_err(|_| unsafe_field("stable_skill_name"))?,
            source_kind: source_kind_from_wire(&self.source_kind)?,
            source_root_identity: identity_value(
                &self.source_root_identity,
                "source_root_identity",
            )?,
            package_version: self
                .package_version
                .as_ref()
                .map(|value| identity_value(value, "package_version"))
                .transpose()?,
            lifecycle_version_id: self
                .lifecycle_version_id
                .as_ref()
                .map(|value| identity_value(value, "lifecycle_version_id"))
                .transpose()?,
            content_hash: identity_value(&self.content_hash, "content_hash")?,
            catalog_scope_fingerprint: identity_value(
                &self.catalog_scope_fingerprint,
                "catalog_scope_fingerprint",
            )?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewMetadata {
    display_name: String,
    description: String,
    category: String,
    tags: Vec<String>,
}
impl SkillPreviewMetadata {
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewDiagnostics {
    scan_verdict: String,
    reason_codes: Vec<String>,
    issue_count: u32,
    missing_requirement_names: Vec<String>,
    required_tools: Vec<String>,
    required_toolsets: Vec<String>,
    required_runtimes: Vec<String>,
}
impl SkillPreviewDiagnostics {
    pub fn scan_verdict(&self) -> &str {
        &self.scan_verdict
    }
    pub fn reason_codes(&self) -> &[String] {
        &self.reason_codes
    }
    pub fn issue_count(&self) -> u32 {
        self.issue_count
    }
    pub fn missing_requirement_names(&self) -> &[String] {
        &self.missing_requirement_names
    }
    pub fn required_tools(&self) -> &[String] {
        &self.required_tools
    }
    pub fn required_toolsets(&self) -> &[String] {
        &self.required_toolsets
    }
    pub fn required_runtimes(&self) -> &[String] {
        &self.required_runtimes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewLinkedFile {
    kind: String,
    relative_path: String,
    size_bytes: u64,
    content_digest: String,
    scan_state: String,
}
impl SkillPreviewLinkedFile {
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }
    pub fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
    pub fn content_digest(&self) -> &str {
        &self.content_digest
    }
    pub fn scan_state(&self) -> &str {
        &self.scan_state
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewExecutableSummary {
    declaration_count: u32,
    state: String,
    enabled: bool,
    approval_required_count: u32,
    required_sandbox_capabilities: Vec<String>,
    reason_codes: Vec<String>,
}
impl SkillPreviewExecutableSummary {
    pub fn declaration_count(&self) -> u32 {
        self.declaration_count
    }
    pub fn state(&self) -> &str {
        &self.state
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn approval_required_count(&self) -> u32 {
        self.approval_required_count
    }
    pub fn required_sandbox_capabilities(&self) -> &[String] {
        &self.required_sandbox_capabilities
    }
    pub fn reason_codes(&self) -> &[String] {
        &self.reason_codes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewProposalSummary {
    proposal_id: SkillAttachmentProposalId,
    status: SkillAttachmentProposalStatus,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
}
impl SkillPreviewProposalSummary {
    pub fn new(
        proposal_id: SkillAttachmentProposalId,
        status: SkillAttachmentProposalStatus,
        created_at: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Self {
        Self {
            proposal_id,
            status,
            created_at,
            expires_at,
        }
    }
    pub fn proposal_id(&self) -> &SkillAttachmentProposalId {
        &self.proposal_id
    }
    pub fn status(&self) -> &SkillAttachmentProposalStatus {
        &self.status
    }
    pub fn created_at(&self) -> OffsetDateTime {
        self.created_at
    }
    pub fn expires_at(&self) -> OffsetDateTime {
        self.expires_at
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewOmittedCounts {
    diagnostics: u32,
    requirements: u32,
    linked_files: u32,
}
impl SkillPreviewOmittedCounts {
    pub fn diagnostics(&self) -> u32 {
        self.diagnostics
    }
    pub fn requirements(&self) -> u32 {
        self.requirements
    }
    pub fn linked_files(&self) -> u32 {
        self.linked_files
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPreviewSnapshot {
    contract_kind: String,
    content_identity: SkillPreviewContentIdentity,
    metadata: SkillPreviewMetadata,
    catalog_generated_at: OffsetDateTime,
    posture: SkillPreviewPosture,
    match_reason_codes: Vec<String>,
    diagnostics: SkillPreviewDiagnostics,
    linked_files: Vec<SkillPreviewLinkedFile>,
    budget: SkillAttachmentBudgetProjection,
    executable: SkillPreviewExecutableSummary,
    proposal: Option<SkillPreviewProposalSummary>,
    reason_codes: Vec<SessionSkillReasonCode>,
    next_action: SkillPreviewNextAction,
    omitted_counts: SkillPreviewOmittedCounts,
    human_summary: String,
}

impl SkillPreviewSnapshot {
    pub fn contract_kind(&self) -> &str {
        &self.contract_kind
    }
    pub fn content_identity(&self) -> &SkillPreviewContentIdentity {
        &self.content_identity
    }
    pub fn metadata(&self) -> &SkillPreviewMetadata {
        &self.metadata
    }
    pub fn catalog_generated_at(&self) -> OffsetDateTime {
        self.catalog_generated_at
    }
    pub fn posture(&self) -> &SkillPreviewPosture {
        &self.posture
    }
    pub fn match_reason_codes(&self) -> &[String] {
        &self.match_reason_codes
    }
    pub fn diagnostics(&self) -> &SkillPreviewDiagnostics {
        &self.diagnostics
    }
    pub fn linked_files(&self) -> &[SkillPreviewLinkedFile] {
        &self.linked_files
    }
    pub fn budget(&self) -> &SkillAttachmentBudgetProjection {
        &self.budget
    }
    pub fn executable(&self) -> &SkillPreviewExecutableSummary {
        &self.executable
    }
    pub fn proposal(&self) -> Option<&SkillPreviewProposalSummary> {
        self.proposal.as_ref()
    }
    pub fn reason_codes(&self) -> &[SessionSkillReasonCode] {
        &self.reason_codes
    }
    pub fn next_action(&self) -> &SkillPreviewNextAction {
        &self.next_action
    }
    pub fn omitted_counts(&self) -> &SkillPreviewOmittedCounts {
        &self.omitted_counts
    }
    pub fn human_summary(&self) -> &str {
        &self.human_summary
    }

    pub(crate) fn attach_proposal(&mut self, proposal: SkillPreviewProposalSummary) {
        self.proposal = Some(proposal);
        self.next_action = SkillPreviewNextAction::Confirm;
    }

    pub(crate) fn add_reason(&mut self, reason: SessionSkillReasonCode) {
        if !self.reason_codes.iter().any(|existing| existing == &reason) {
            self.reason_codes.push(reason);
            self.reason_codes
                .sort_by(|left, right| left.as_str().cmp(right.as_str()));
        }
    }

    pub(crate) fn set_no_confirmation(&mut self) {
        self.proposal = None;
        self.next_action = SkillPreviewNextAction::None;
    }

    pub(crate) fn degrade(&mut self, reason: SessionSkillReasonCode) {
        self.posture = SkillPreviewPosture::Degraded;
        self.proposal = None;
        self.next_action = SkillPreviewNextAction::Retry;
        self.add_reason(reason);
        self.add_reason(SessionSkillReasonCode::PreviewDegraded);
    }
}

pub struct SkillPreviewBuildInput {
    pub identity_version: u32,
    pub source_root_identity: String,
    pub request: ValidatedPreviewSkillForSessionRequest,
    pub catalog_scope_fingerprint: String,
    pub catalog_generated_at: OffsetDateTime,
    pub catalog_entry: SkillCatalogEntrySnapshot,
    pub package: SkillPackageDescriptor,
    pub lifecycle_version_id: Option<String>,
    pub attachment_decision: SkillAttachmentDecision,
    pub budget_projection: SkillAttachmentBudgetProjection,
    pub executable_source: Option<LocalExecutableSourceSnapshot>,
    pub match_reason_codes: Vec<String>,
}

pub fn project_skill_preview_budget(
    package: &SkillPackageDescriptor,
) -> SkillAttachmentBudgetProjection {
    let blocks = super::skill_prompt_renderer::skill_context_blocks_with_references(package);
    let projection = project_skill_authoring_render(&blocks, &[]);
    SkillAttachmentBudgetProjection {
        estimated_context_bytes: projection.estimated_bytes,
        estimated_context_tokens: projection.estimated_tokens,
        context_limit_tokens: Some(projection.limit_bytes.div_ceil(4)),
        posture: match projection.budget_posture {
            SkillAuthoringBudgetPosture::WithinLimit => SkillAttachmentBudgetPosture::Fits,
            SkillAuthoringBudgetPosture::ExceedsLimit => SkillAttachmentBudgetPosture::Blocked,
            SkillAuthoringBudgetPosture::Unknown(_) => SkillAttachmentBudgetPosture::Blocked,
        },
    }
}

pub fn build_skill_preview_snapshot(
    input: SkillPreviewBuildInput,
) -> Result<SkillPreviewSnapshot, SkillPreviewBuildError> {
    if input.request.skill_name().as_str() != input.catalog_entry.identity().stable_name()
        || input.request.skill_name().as_str() != input.package.metadata.name
    {
        return Err(unsafe_field("stable_skill_name"));
    }
    validate_digest(
        &input.catalog_scope_fingerprint,
        "catalog_scope_fingerprint",
    )?;
    let metadata = SkillPreviewMetadata {
        display_name: bounded_text(
            input.catalog_entry.display_name(),
            "display_name",
            MAX_SKILL_PREVIEW_TEXT_BYTES,
        )?,
        description: bounded_text(
            input.catalog_entry.description(),
            "description",
            MAX_SKILL_PREVIEW_TEXT_BYTES,
        )?,
        category: bounded_text(
            input.catalog_entry.category(),
            "category",
            MAX_SKILL_PREVIEW_TEXT_BYTES,
        )?,
        tags: bounded_list(
            input.catalog_entry.tags(),
            MAX_SKILL_PREVIEW_TAGS,
            MAX_SKILL_PREVIEW_TAG_BYTES,
            "tag",
        )?,
    };
    let mut linked_files = input
        .package
        .linked_files
        .iter()
        .map(|file| {
            validate_relative_path(&file.relative_path)?;
            validate_digest_or_unavailable(&file.content_digest, "linked_file.content_digest")?;
            Ok(SkillPreviewLinkedFile {
                kind: linked_file_kind(&file.kind).to_owned(),
                relative_path: file.relative_path.clone(),
                size_bytes: file.size_bytes,
                content_digest: file.content_digest.clone(),
                scan_state: linked_scan_state(&file.scan_state).to_owned(),
            })
        })
        .collect::<Result<Vec<_>, SkillPreviewBuildError>>()?;
    linked_files.sort_by(|left, right| {
        linked_kind_rank(&left.kind)
            .cmp(&linked_kind_rank(&right.kind))
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    let omitted_linked = linked_files
        .len()
        .saturating_sub(MAX_SKILL_PREVIEW_LINKED_FILES) as u32;
    linked_files.truncate(MAX_SKILL_PREVIEW_LINKED_FILES);

    let mut diagnostic_reasons = input
        .catalog_entry
        .diagnostics()
        .reason_codes()
        .iter()
        .map(|reason| reason.as_str().to_owned())
        .collect::<Vec<_>>();
    diagnostic_reasons.extend(
        input
            .package
            .scan
            .reasons
            .iter()
            .map(|_| "skill.preview.scan_diagnostic_withheld".to_owned()),
    );
    diagnostic_reasons.sort();
    diagnostic_reasons.dedup();
    let omitted_diagnostics = diagnostic_reasons
        .len()
        .saturating_sub(MAX_SKILL_PREVIEW_DIAGNOSTICS) as u32;
    diagnostic_reasons.truncate(MAX_SKILL_PREVIEW_DIAGNOSTICS);

    let mut missing = input
        .catalog_entry
        .readiness()
        .missing_requirement_names()
        .to_vec();
    missing.sort();
    missing.dedup();
    let mut required_tools = input.package.conditions.requires_tools.clone();
    required_tools.sort();
    required_tools.dedup();
    let mut required_toolsets = input.package.conditions.requires_toolsets.clone();
    required_toolsets.sort();
    required_toolsets.dedup();
    let required_runtimes = Vec::new();
    let requirement_total = missing.len() + required_tools.len() + required_toolsets.len();
    let omitted_requirements =
        requirement_total.saturating_sub(MAX_SKILL_PREVIEW_REQUIREMENTS) as u32;
    truncate_requirement_lists(
        &mut missing,
        &mut required_tools,
        &mut required_toolsets,
        MAX_SKILL_PREVIEW_REQUIREMENTS,
    );

    if !matches!(input.identity_version, 1 | 2) {
        return Err(unsafe_field("identity_version"));
    }
    let content_hash = if input.identity_version == 1 {
        derive_package_content_hash(&input.package)
    } else {
        derive_package_content_hash_v2(&input.package)
    };
    let source_kind = session_source_kind(&input.package.source.kind);
    let source_root_identity = if input.identity_version == 1 {
        opaque_digest(&[
            source_kind.as_str().as_bytes(),
            input.package.source.root_label.as_bytes(),
        ])
    } else {
        validate_digest(&input.source_root_identity, "source_root_identity")?;
        opaque_digest(&[
            input.source_root_identity.as_bytes(),
            input
                .package
                .source
                .relative_package_path
                .as_deref()
                .unwrap_or("")
                .as_bytes(),
        ])
    };
    let decision_reason = match &input.attachment_decision {
        SkillAttachmentDecision::Attach(_) => "attachable",
        SkillAttachmentDecision::Skip(skipped) => skipped.reason_code.as_str(),
    };
    let attachment_decision_digest =
        derive_decision_digest(&content_hash, &input.package, decision_reason);
    let identity = SkillPreviewContentIdentity {
        identity_version: input.identity_version,
        stable_skill_name: input.request.skill_name().as_str().to_owned(),
        source_kind: source_kind.as_str().to_owned(),
        source_root_identity,
        package_version: Some(bounded_identity(
            &input.package.metadata.version,
            "package_version",
        )?),
        lifecycle_version_id: input
            .lifecycle_version_id
            .map(|value| bounded_identity(&value, "lifecycle_version_id"))
            .transpose()?,
        content_hash,
        catalog_scope_fingerprint: input.catalog_scope_fingerprint,
        attachment_decision_digest,
    };
    identity.proposal_identity()?;

    let (posture, mut reason_codes, next_action) = preview_posture(
        &input.attachment_decision,
        &input.package,
        &input.budget_projection,
    );
    reason_codes.push(SessionSkillReasonCode::PreviewContentWithheld);
    reason_codes.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    reason_codes.dedup();
    let executable = executable_summary(input.executable_source.as_ref());
    let human_summary = bounded_text(
        input.catalog_entry.human_summary(),
        "human_summary",
        MAX_SKILL_PREVIEW_TEXT_BYTES,
    )?;
    let mut snapshot = SkillPreviewSnapshot {
        contract_kind: "skill_preview".to_owned(),
        content_identity: identity,
        metadata,
        catalog_generated_at: input.catalog_generated_at,
        posture,
        match_reason_codes: bounded_reason_list(input.match_reason_codes)?,
        diagnostics: SkillPreviewDiagnostics {
            scan_verdict: scan_verdict(&input.package.scan.verdict).to_owned(),
            reason_codes: diagnostic_reasons,
            issue_count: input.catalog_entry.diagnostics().issue_count(),
            missing_requirement_names: bounded_list(
                &missing,
                MAX_SKILL_PREVIEW_REQUIREMENTS,
                128,
                "requirement",
            )?,
            required_tools: bounded_list(
                &required_tools,
                MAX_SKILL_PREVIEW_REQUIREMENTS,
                128,
                "required_tool",
            )?,
            required_toolsets: bounded_list(
                &required_toolsets,
                MAX_SKILL_PREVIEW_REQUIREMENTS,
                128,
                "required_toolset",
            )?,
            required_runtimes,
        },
        linked_files,
        budget: input.budget_projection,
        executable,
        proposal: None,
        reason_codes,
        next_action,
        omitted_counts: SkillPreviewOmittedCounts {
            diagnostics: omitted_diagnostics,
            requirements: omitted_requirements,
            linked_files: omitted_linked,
        },
        human_summary,
    };
    reduce_snapshot_to_bound(&mut snapshot)?;
    Ok(snapshot)
}

pub fn project_skill_preview_tool_json(
    snapshot: &SkillPreviewSnapshot,
) -> Result<String, SkillPreviewBuildError> {
    let mut reduced = snapshot.clone();
    reduce_snapshot_to_bound(&mut reduced)?;
    serde_json::to_string(&reduced).map_err(|_| unsafe_field("serialization"))
}

fn reduce_snapshot_to_bound(
    snapshot: &mut SkillPreviewSnapshot,
) -> Result<(), SkillPreviewBuildError> {
    loop {
        let bytes = serde_json::to_vec(snapshot).map_err(|_| unsafe_field("serialization"))?;
        if bytes.len() <= MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES {
            return Ok(());
        }
        if snapshot.linked_files.pop().is_some() {
            snapshot.omitted_counts.linked_files += 1;
            continue;
        }
        if snapshot.diagnostics.required_tools.pop().is_some() {
            snapshot.omitted_counts.requirements += 1;
            continue;
        }
        if snapshot.diagnostics.required_toolsets.pop().is_some() {
            snapshot.omitted_counts.requirements += 1;
            continue;
        }
        if snapshot
            .diagnostics
            .missing_requirement_names
            .pop()
            .is_some()
        {
            snapshot.omitted_counts.requirements += 1;
            continue;
        }
        if snapshot.diagnostics.reason_codes.pop().is_some() {
            snapshot.omitted_counts.diagnostics += 1;
            continue;
        }
        return Err(SkillPreviewBuildError::UnsafeProjection(
            "mandatory preview fields exceed 16384 bytes".to_owned(),
        ));
    }
}

fn preview_posture(
    decision: &SkillAttachmentDecision,
    package: &SkillPackageDescriptor,
    budget: &SkillAttachmentBudgetProjection,
) -> (
    SkillPreviewPosture,
    Vec<SessionSkillReasonCode>,
    SkillPreviewNextAction,
) {
    if budget.posture == SkillAttachmentBudgetPosture::Blocked {
        return (
            SkillPreviewPosture::BudgetBlocked,
            vec![SessionSkillReasonCode::PreviewBudgetBlocked],
            SkillPreviewNextAction::Inspect,
        );
    }
    match decision {
        SkillAttachmentDecision::Attach(_)
            if package.scan.verdict == SkillPackageScanVerdict::Warn =>
        {
            (
                SkillPreviewPosture::Warn,
                vec![SessionSkillReasonCode::PreviewReady],
                SkillPreviewNextAction::None,
            )
        }
        SkillAttachmentDecision::Attach(_) => (
            SkillPreviewPosture::Ready,
            vec![SessionSkillReasonCode::PreviewReady],
            SkillPreviewNextAction::None,
        ),
        SkillAttachmentDecision::Skip(skipped)
            if matches!(
                skipped.reason_code.as_str(),
                "setup_needed" | "missing_required_tool" | "missing_required_toolset"
            ) =>
        {
            (
                SkillPreviewPosture::SetupRequired,
                vec![SessionSkillReasonCode::PreviewSetupRequired],
                SkillPreviewNextAction::CompleteSetup,
            )
        }
        SkillAttachmentDecision::Skip(skipped)
            if matches!(
                skipped.reason_code.as_str(),
                "fallback_tool_available" | "fallback_toolset_available" | "platform_mismatch"
            ) =>
        {
            (
                SkillPreviewPosture::Degraded,
                vec![SessionSkillReasonCode::PreviewDegraded],
                SkillPreviewNextAction::Inspect,
            )
        }
        SkillAttachmentDecision::Skip(_) => (
            SkillPreviewPosture::Blocked,
            vec![SessionSkillReasonCode::PreviewBlocked],
            SkillPreviewNextAction::Inspect,
        ),
    }
}

fn executable_summary(
    source: Option<&LocalExecutableSourceSnapshot>,
) -> SkillPreviewExecutableSummary {
    match source {
        Some(source) => {
            let mut capabilities = source.required_sandbox_capabilities.clone();
            capabilities.sort();
            capabilities.dedup();
            SkillPreviewExecutableSummary {
                declaration_count: source.tool_count.min(u32::MAX as usize) as u32,
                state: format!("{:?}", source.state).to_ascii_lowercase(),
                enabled: source.enabled,
                approval_required_count: source.requires_approval_count.min(u32::MAX as usize)
                    as u32,
                required_sandbox_capabilities: capabilities,
                reason_codes: vec![format!("{:?}", source.reason_code).to_ascii_lowercase()],
            }
        }
        None => SkillPreviewExecutableSummary {
            declaration_count: 0,
            state: "absent".to_owned(),
            enabled: false,
            approval_required_count: 0,
            required_sandbox_capabilities: vec![],
            reason_codes: vec![],
        },
    }
}

pub fn derive_package_content_hash_v2(package: &SkillPackageDescriptor) -> String {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, b"zen.skill.content.v2");
    for (field, value) in [
        ("name", package.metadata.name.as_str()),
        ("description", package.metadata.description.as_str()),
        ("category", package.metadata.category.as_str()),
        ("version", package.metadata.version.as_str()),
        ("format", package_format_label(&package.format)),
    ] {
        hash_part(&mut hasher, field.as_bytes());
        hash_part(&mut hasher, value.as_bytes());
    }
    hash_part(
        &mut hasher,
        &(package.context_blocks.len() as u64).to_be_bytes(),
    );
    for block in &package.context_blocks {
        hash_part(&mut hasher, b"context_title");
        hash_part(&mut hasher, block.title.as_bytes());
        hash_part(&mut hasher, b"context_content");
        hash_part(&mut hasher, block.content.as_bytes());
    }
    for (field, values) in [
        ("tags", &package.metadata.tags),
        ("platforms", &package.conditions.platforms),
        ("requires_tools", &package.conditions.requires_tools),
        ("requires_toolsets", &package.conditions.requires_toolsets),
        ("fallback_tools", &package.conditions.fallback_for_tools),
        (
            "fallback_toolsets",
            &package.conditions.fallback_for_toolsets,
        ),
        (
            "environment",
            &package.readiness.required_environment_variables,
        ),
        ("configuration", &package.readiness.required_config_keys),
    ] {
        hash_string_set(&mut hasher, field, values);
    }
    if !package.readiness.required_references.is_empty() {
        hash_string_set(
            &mut hasher,
            "required_references",
            &package.readiness.required_references,
        );
    }
    hash_stage_conditions(&mut hasher, package);
    let mut files = package.linked_files.iter().collect::<Vec<_>>();
    files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    hash_part(&mut hasher, &(files.len() as u64).to_be_bytes());
    for file in files {
        let file_size = file.size_bytes.to_string();
        for (field, value) in [
            ("file_path", file.relative_path.as_str()),
            ("file_kind", linked_file_kind(&file.kind)),
            ("file_size", file_size.as_str()),
            ("file_content", file.content_digest.as_str()),
        ] {
            hash_part(&mut hasher, field.as_bytes());
            hash_part(&mut hasher, value.as_bytes());
        }
    }
    format!("sha256:{:x}", hasher.finalize())
}

// Packages without stage metadata retain their existing v1 and v2 bindings.
fn hash_stage_conditions(hasher: &mut Sha256, package: &SkillPackageDescriptor) {
    if !package.conditions.stages.is_empty() {
        hash_string_set(hasher, "stages", &package.conditions.stages);
    }
    if let Some(group) = &package.conditions.exclusive_group {
        hash_part(hasher, b"exclusive_group");
        hash_part(hasher, group.as_bytes());
    }
}

fn hash_string_set(hasher: &mut Sha256, field: &str, values: &[String]) {
    hash_part(hasher, field.as_bytes());
    let values = values.iter().collect::<std::collections::BTreeSet<_>>();
    hash_part(hasher, &(values.len() as u64).to_be_bytes());
    for value in values {
        hash_part(hasher, value.as_bytes());
    }
}

fn derive_package_content_hash(package: &SkillPackageDescriptor) -> String {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, package.metadata.name.as_bytes());
    hash_part(
        &mut hasher,
        source_kind_label(&package.source.kind).as_bytes(),
    );
    hash_part(
        &mut hasher,
        opaque_digest(&[
            source_kind_label(&package.source.kind).as_bytes(),
            package.source.root_label.as_bytes(),
        ])
        .as_bytes(),
    );
    hash_part(&mut hasher, package.metadata.version.as_bytes());
    for block in &package.context_blocks {
        hash_part(&mut hasher, block.title.as_bytes());
        hash_part(
            &mut hasher,
            Sha256::digest(block.content.as_bytes()).as_slice(),
        );
    }
    if !package.readiness.required_references.is_empty() {
        hash_string_set(
            &mut hasher,
            "required_references",
            &package.readiness.required_references,
        );
    }
    hash_stage_conditions(&mut hasher, package);
    let mut files = package.linked_files.iter().collect::<Vec<_>>();
    files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    for file in files {
        for value in [
            file.relative_path.as_str(),
            linked_file_kind(&file.kind),
            &file.size_bytes.to_string(),
            &file.content_digest,
            linked_scan_state(&file.scan_state),
        ] {
            hash_part(&mut hasher, value.as_bytes());
        }
    }
    hash_part(&mut hasher, scan_verdict(&package.scan.verdict).as_bytes());
    hash_part(
        &mut hasher,
        if package.is_attachable {
            b"true"
        } else {
            b"false"
        },
    );
    format!("sha256:{:x}", hasher.finalize())
}

fn derive_decision_digest(
    content_hash: &str,
    package: &SkillPackageDescriptor,
    decision_reason: &str,
) -> String {
    let mut hasher = Sha256::new();
    for value in [
        content_hash,
        scan_verdict(&package.scan.verdict),
        decision_reason,
        SKILL_ATTACHMENT_POLICY_VERSION,
        if package.is_attachable {
            "attachable"
        } else {
            "not_attachable"
        },
    ] {
        hash_part(&mut hasher, value.as_bytes());
    }
    let mut reasons = package.scan.reasons.clone();
    reasons.sort();
    reasons.dedup();
    for reason in reasons {
        hash_part(&mut hasher, opaque_digest(&[reason.as_bytes()]).as_bytes());
    }
    let mut readiness_facts = package
        .readiness
        .required_environment_variables
        .iter()
        .chain(package.readiness.required_config_keys.iter())
        .chain(package.readiness.required_references.iter())
        .chain(package.conditions.requires_tools.iter())
        .chain(package.conditions.requires_toolsets.iter())
        .cloned()
        .collect::<Vec<_>>();
    readiness_facts.sort();
    readiness_facts.dedup();
    for fact in readiness_facts {
        hash_part(&mut hasher, opaque_digest(&[fact.as_bytes()]).as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

fn hash_part(hasher: &mut Sha256, value: &[u8]) {
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value);
}
fn opaque_digest(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hash_part(&mut hasher, part);
    }
    format!("sha256:{:x}", hasher.finalize())
}
fn source_kind_label(kind: &SkillPackageSourceKind) -> &'static str {
    match kind {
        SkillPackageSourceKind::Workspace => "workspace",
        SkillPackageSourceKind::Profile => "profile",
        SkillPackageSourceKind::Static => "static",
    }
}
fn package_format_label(format: &zen_agent_domain::SkillPackageFormat) -> &'static str {
    match format {
        zen_agent_domain::SkillPackageFormat::DirectorySkillPackage => "directory",
        zen_agent_domain::SkillPackageFormat::LegacyJsonDescriptor => "legacy_json",
        zen_agent_domain::SkillPackageFormat::StaticCompatibility => "static",
    }
}
fn session_source_kind(kind: &SkillPackageSourceKind) -> SessionSkillSourceKind {
    match kind {
        SkillPackageSourceKind::Workspace => SessionSkillSourceKind::Workspace,
        SkillPackageSourceKind::Profile => SessionSkillSourceKind::Profile,
        SkillPackageSourceKind::Static => SessionSkillSourceKind::Static,
    }
}
fn source_kind_from_wire(value: &str) -> Result<SessionSkillSourceKind, SkillPreviewBuildError> {
    match value {
        "workspace" => Ok(SessionSkillSourceKind::Workspace),
        "profile" => Ok(SessionSkillSourceKind::Profile),
        "static" => Ok(SessionSkillSourceKind::Static),
        _ => Err(unsafe_field("source_kind")),
    }
}
fn scan_verdict(value: &SkillPackageScanVerdict) -> &'static str {
    match value {
        SkillPackageScanVerdict::Allow => "allow",
        SkillPackageScanVerdict::Warn => "warn",
        SkillPackageScanVerdict::Block => "block",
    }
}
fn linked_file_kind(value: &SkillLinkedFileKind) -> &'static str {
    match value {
        SkillLinkedFileKind::Reference => "reference",
        SkillLinkedFileKind::Template => "template",
        SkillLinkedFileKind::Script => "script",
        SkillLinkedFileKind::Asset => "asset",
        SkillLinkedFileKind::Other => "other",
    }
}
fn linked_scan_state(value: &SkillLinkedFileScanState) -> &'static str {
    match value {
        SkillLinkedFileScanState::Allow => "allow",
        SkillLinkedFileScanState::Warn => "warn",
        SkillLinkedFileScanState::Block => "block",
    }
}
fn linked_kind_rank(value: &str) -> u8 {
    match value {
        "reference" => 0,
        "template" => 1,
        "script" => 2,
        "asset" => 3,
        _ => 4,
    }
}

fn validate_visible_text(
    value: &str,
    field: &str,
    max: usize,
    allow_empty: bool,
) -> Result<(), SkillPreviewBuildError> {
    if (!allow_empty && value.is_empty())
        || value.len() > max
        || value.chars().any(char::is_control)
    {
        return Err(SkillPreviewBuildError::InvalidRequest(format!(
            "{field} must be bounded visible text"
        )));
    }
    Ok(())
}
fn bounded_text(value: &str, field: &str, max: usize) -> Result<String, SkillPreviewBuildError> {
    // YAML folded scalars (`description: >`) clip with a trailing newline. Trim so
    // catalog-legal package text is projectable without failing as unsafe.
    let value = value.trim();
    validate_visible_text(value, field, max, false).map_err(|_| unsafe_field(field))?;
    Ok(value.to_owned())
}
fn bounded_identity(value: &str, field: &str) -> Result<String, SkillPreviewBuildError> {
    identity_value(value, field).map(|identity| identity.as_str().to_owned())
}
fn identity_value(
    value: &str,
    field: &str,
) -> Result<SessionSkillIdentityValue, SkillPreviewBuildError> {
    SessionSkillIdentityValue::new(value.to_owned()).map_err(|_| unsafe_field(field))
}
fn validate_digest(value: &str, field: &str) -> Result<(), SkillPreviewBuildError> {
    if value.len() != 71
        || !value.starts_with("sha256:")
        || !value[7..]
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
    {
        return Err(unsafe_field(field));
    }
    Ok(())
}
fn validate_digest_or_unavailable(value: &str, field: &str) -> Result<(), SkillPreviewBuildError> {
    if value == "sha256:unavailable" {
        Ok(())
    } else {
        validate_digest(value, field)
    }
}
fn validate_relative_path(value: &str) -> Result<(), SkillPreviewBuildError> {
    if value.is_empty()
        || value.len() > MAX_SKILL_PREVIEW_RELATIVE_PATH_BYTES
        || value.contains('\\')
        || value.chars().any(char::is_control)
    {
        return Err(unsafe_field("linked_file.relative_path"));
    }
    let path = std::path::Path::new(value);
    if path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(unsafe_field("linked_file.relative_path"));
    }
    Ok(())
}
fn bounded_list(
    values: &[String],
    max_items: usize,
    max_bytes: usize,
    field: &str,
) -> Result<Vec<String>, SkillPreviewBuildError> {
    values
        .iter()
        .take(max_items)
        .map(|value| bounded_text(value, field, max_bytes))
        .collect()
}
fn bounded_reason_list(mut values: Vec<String>) -> Result<Vec<String>, SkillPreviewBuildError> {
    values.sort();
    values.dedup();
    bounded_list(&values, MAX_SKILL_PREVIEW_DIAGNOSTICS, 128, "reason_code")
}
fn truncate_requirement_lists(
    first: &mut Vec<String>,
    second: &mut Vec<String>,
    third: &mut Vec<String>,
    max: usize,
) {
    let mut remaining = max;
    for values in [first, second, third] {
        values.truncate(remaining);
        remaining = remaining.saturating_sub(values.len());
    }
}
fn unsafe_field(field: &str) -> SkillPreviewBuildError {
    SkillPreviewBuildError::UnsafeProjection(format!("{field} is not safe to project"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{
        SkillPackageConditionSummary, SkillPackageFormat, SkillPackageMetadata,
        SkillPackageReadiness, SkillPackageScanReport, SkillPackageSource,
    };

    fn package_with_required_references(required: Vec<String>) -> SkillPackageDescriptor {
        SkillPackageDescriptor {
            metadata: SkillPackageMetadata {
                name: "skill.test".to_owned(),
                description: "Test package.".to_owned(),
                version: "1.0.0".to_owned(),
                category: "test".to_owned(),
                tags: vec![],
            },
            source: SkillPackageSource {
                kind: SkillPackageSourceKind::Workspace,
                root_label: "workspace".to_owned(),
                relative_package_path: Some("skills/test".to_owned()),
                manifest_sha256: None,
            },
            format: SkillPackageFormat::DirectorySkillPackage,
            conditions: SkillPackageConditionSummary::default(),
            readiness: SkillPackageReadiness {
                required_environment_variables: vec![],
                required_config_keys: vec![],
                required_references: required,
            },
            context_blocks: vec![],
            linked_files: vec![],
            scan: SkillPackageScanReport {
                verdict: SkillPackageScanVerdict::Allow,
                reasons: vec![],
            },
            is_attachable: true,
            may_be_runtime_owner: false,
        }
    }

    #[test]
    fn proposal_binds_stage_conditions_for_both_identity_versions() {
        let mut package = package_with_required_references(vec![]);
        let binding = |pkg: &SkillPackageDescriptor| {
            [derive_package_content_hash_v2(pkg), derive_package_content_hash(pkg)]
                .map(|hash| derive_decision_digest(&hash, pkg, "attachable"))
        };
        let original = binding(&package);
        package.conditions.stages = vec!["review".into(), "plan".into()];
        let staged = binding(&package);
        package.conditions.stages.reverse();
        assert_eq!(staged, binding(&package));
        package.conditions.exclusive_group = Some("workflow".into());
        let grouped = binding(&package);
        for index in 0..2 {
            assert_ne!(original[index], staged[index]);
            assert_ne!(staged[index], grouped[index]);
        }
    }

    #[test]
    fn package_content_hash_changes_when_required_references_change() {
        let baseline = derive_package_content_hash_v2(&package_with_required_references(vec![]));
        let with_required = derive_package_content_hash_v2(&package_with_required_references(
            vec!["references/guide.md".to_owned()],
        ));
        assert_ne!(baseline, with_required);
    }
}
