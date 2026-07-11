use std::collections::BTreeSet;

pub const MAX_SKILL_AUTHORING_NAME_BYTES: usize = 64;
pub const MAX_SKILL_AUTHORING_DESCRIPTION_BYTES: usize = 512;
pub const MAX_SKILL_AUTHORING_CATEGORY_BYTES: usize = 64;
pub const MAX_SKILL_AUTHORING_TAG_BYTES: usize = 32;
pub const MAX_SKILL_AUTHORING_TAGS: usize = 16;
pub const MAX_SKILL_AUTHORING_PROMPT_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateSkillPackageRequest {
    pub workspace_id: String,
    pub name: String,
    pub description: String,
    pub category: Option<String>,
    pub tags: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSkillPackageRequest {
    pub workspace_id: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRunSkillPackageRequest {
    pub workspace_id: String,
    pub name: String,
    pub fixture_prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCreateSkillPackageRequest {
    workspace_id: String,
    name: String,
    description: String,
    category: Option<String>,
    tags: Vec<String>,
}
impl ValidatedCreateSkillPackageRequest {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCheckSkillPackageRequest {
    workspace_id: String,
    name: String,
}
impl ValidatedCheckSkillPackageRequest {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedDryRunSkillPackageRequest {
    workspace_id: String,
    name: String,
    fixture_prompt: String,
}
impl ValidatedDryRunSkillPackageRequest {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn fixture_prompt(&self) -> &str {
        &self.fixture_prompt
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillAuthoringValidationError {
    EmptyWorkspace,
    InvalidName,
    InvalidDescription,
    InvalidCategory,
    TooManyTags {
        actual: usize,
        maximum: usize,
    },
    InvalidTag,
    EmptyPrompt,
    PromptTooLarge {
        actual_bytes: usize,
        maximum_bytes: usize,
    },
}
impl std::fmt::Display for SkillAuthoringValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyWorkspace => f.write_str("skill authoring workspace must not be empty"),
            Self::InvalidName => f.write_str("skill authoring name is invalid"),
            Self::InvalidDescription => f.write_str("skill authoring description is invalid"),
            Self::InvalidCategory => f.write_str("skill authoring category is invalid"),
            Self::TooManyTags { actual, maximum } => write!(f, "skill authoring has {actual} tags; maximum is {maximum}"),
            Self::InvalidTag => f.write_str("skill authoring tag is invalid"),
            Self::EmptyPrompt => f.write_str("skill authoring fixture prompt must not be empty"),
            Self::PromptTooLarge { actual_bytes, maximum_bytes } => write!(f, "skill authoring fixture prompt is {actual_bytes} bytes; maximum is {maximum_bytes}"),
        }
    }
}
impl std::error::Error for SkillAuthoringValidationError {}

fn validate_workspace(value: String) -> Result<String, SkillAuthoringValidationError> {
    let value = value.trim().to_owned();
    if value.is_empty() {
        Err(SkillAuthoringValidationError::EmptyWorkspace)
    } else {
        Ok(value)
    }
}
fn reserved_skill_name(value: &str) -> bool {
    matches!(value, "." | ".." | "con" | "prn" | "aux" | "nul")
        || (value.len() == 4
            && (value.starts_with("com") || value.starts_with("lpt"))
            && matches!(value.as_bytes()[3], b'1'..=b'9'))
}
fn valid_skill_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SKILL_AUTHORING_NAME_BYTES
        && value == value.to_ascii_lowercase()
        && !reserved_skill_name(value)
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn validate_name(value: String) -> Result<String, SkillAuthoringValidationError> {
    let value = value.trim().to_owned();
    if valid_skill_name(&value) {
        Ok(value)
    } else {
        Err(SkillAuthoringValidationError::InvalidName)
    }
}

pub fn validate_create_skill_package_request(
    request: CreateSkillPackageRequest,
) -> Result<ValidatedCreateSkillPackageRequest, SkillAuthoringValidationError> {
    let workspace_id = validate_workspace(request.workspace_id)?;
    let name = validate_name(request.name)?;
    let description = request.description.trim().to_owned();
    if description.is_empty() || description.len() > MAX_SKILL_AUTHORING_DESCRIPTION_BYTES {
        return Err(SkillAuthoringValidationError::InvalidDescription);
    }
    let category = request
        .category
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    if category
        .as_ref()
        .is_some_and(|v| v.len() > MAX_SKILL_AUTHORING_CATEGORY_BYTES)
    {
        return Err(SkillAuthoringValidationError::InvalidCategory);
    }
    if request.tags.len() > MAX_SKILL_AUTHORING_TAGS {
        return Err(SkillAuthoringValidationError::TooManyTags {
            actual: request.tags.len(),
            maximum: MAX_SKILL_AUTHORING_TAGS,
        });
    }
    let mut tags = BTreeSet::new();
    for tag in request.tags {
        let tag = tag.trim().to_ascii_lowercase();
        if tag.is_empty() || tag.len() > MAX_SKILL_AUTHORING_TAG_BYTES {
            return Err(SkillAuthoringValidationError::InvalidTag);
        }
        tags.insert(tag);
    }
    Ok(ValidatedCreateSkillPackageRequest {
        workspace_id,
        name,
        description,
        category,
        tags: tags.into_iter().collect(),
    })
}
pub fn validate_check_skill_package_request(
    request: CheckSkillPackageRequest,
) -> Result<ValidatedCheckSkillPackageRequest, SkillAuthoringValidationError> {
    Ok(ValidatedCheckSkillPackageRequest {
        workspace_id: validate_workspace(request.workspace_id)?,
        name: validate_name(request.name)?,
    })
}
pub fn validate_dry_run_skill_package_request(
    request: DryRunSkillPackageRequest,
) -> Result<ValidatedDryRunSkillPackageRequest, SkillAuthoringValidationError> {
    let workspace_id = validate_workspace(request.workspace_id)?;
    let name = validate_name(request.name)?;
    let fixture_prompt = request.fixture_prompt.trim().to_owned();
    if fixture_prompt.is_empty() {
        return Err(SkillAuthoringValidationError::EmptyPrompt);
    }
    if fixture_prompt.len() > MAX_SKILL_AUTHORING_PROMPT_BYTES {
        return Err(SkillAuthoringValidationError::PromptTooLarge {
            actual_bytes: fixture_prompt.len(),
            maximum_bytes: MAX_SKILL_AUTHORING_PROMPT_BYTES,
        });
    }
    Ok(ValidatedDryRunSkillPackageRequest {
        workspace_id,
        name,
        fixture_prompt,
    })
}

use zen_agent_domain::{
    SkillActionReasonCode, SkillAuthoringIssueCode, SkillAuthoringPosture, SkillAuthoringSeverity,
    SkillAuthoringSourceKind, SkillReasonCode,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringIssueInput {
    pub severity: SkillAuthoringSeverity,
    pub code: SkillAuthoringIssueCode,
    pub source_kind: SkillAuthoringSourceKind,
    pub relative_source_path: Option<String>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
    pub next_action: SkillActionReasonCode,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringRequirementInput {
    pub kind: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringIssueSnapshot {
    severity: SkillAuthoringSeverity,
    code: SkillAuthoringIssueCode,
    source_kind: SkillAuthoringSourceKind,
    relative_source_path: Option<String>,
    line: Option<u32>,
    column: Option<u32>,
    message: String,
    next_action: SkillActionReasonCode,
}
impl SkillAuthoringIssueSnapshot {
    pub fn severity(&self) -> &SkillAuthoringSeverity {
        &self.severity
    }
    pub fn code(&self) -> &SkillAuthoringIssueCode {
        &self.code
    }
    pub fn source_kind(&self) -> &SkillAuthoringSourceKind {
        &self.source_kind
    }
    pub fn relative_source_path(&self) -> Option<&str> {
        self.relative_source_path.as_deref()
    }
    pub fn line(&self) -> Option<u32> {
        self.line
    }
    pub fn column(&self) -> Option<u32> {
        self.column
    }
    pub fn message(&self) -> &str {
        &self.message
    }
    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringIssueCounts {
    errors: u32,
    warnings: u32,
    infos: u32,
}
impl SkillAuthoringIssueCounts {
    pub fn errors(&self) -> u32 {
        self.errors
    }
    pub fn warnings(&self) -> u32 {
        self.warnings
    }
    pub fn infos(&self) -> u32 {
        self.infos
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringCheckSnapshot {
    workspace_id: String,
    stable_name: String,
    catalog_fingerprint: String,
    posture: SkillAuthoringPosture,
    issues: Vec<SkillAuthoringIssueSnapshot>,
    counts: SkillAuthoringIssueCounts,
    next_action: SkillActionReasonCode,
}
impl SkillAuthoringCheckSnapshot {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn stable_name(&self) -> &str {
        &self.stable_name
    }
    pub fn catalog_fingerprint(&self) -> &str {
        &self.catalog_fingerprint
    }
    pub fn posture(&self) -> &SkillAuthoringPosture {
        &self.posture
    }
    pub fn issues(&self) -> &[SkillAuthoringIssueSnapshot] {
        &self.issues
    }
    pub fn counts(&self) -> &SkillAuthoringIssueCounts {
        &self.counts
    }
    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringCreateSnapshot {
    workspace_id: String,
    stable_name: String,
    relative_package_path: String,
    posture: SkillAuthoringPosture,
    check: Option<SkillAuthoringCheckSnapshot>,
    failure_reason: Option<SkillReasonCode>,
    next_action: SkillActionReasonCode,
}
impl SkillAuthoringCreateSnapshot {
    pub fn workspace_id(&self) -> &str {
        &self.workspace_id
    }
    pub fn stable_name(&self) -> &str {
        &self.stable_name
    }
    pub fn relative_package_path(&self) -> &str {
        &self.relative_package_path
    }
    pub fn posture(&self) -> &SkillAuthoringPosture {
        &self.posture
    }
    pub fn check(&self) -> Option<&SkillAuthoringCheckSnapshot> {
        self.check.as_ref()
    }
    pub fn failure_reason(&self) -> Option<SkillReasonCode> {
        self.failure_reason.clone()
    }
    pub fn next_action(&self) -> &SkillActionReasonCode {
        &self.next_action
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringRequirementSnapshot {
    kind: String,
    name: String,
}
impl SkillAuthoringRequirementSnapshot {
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringDryRunSnapshot {
    check: SkillAuthoringCheckSnapshot,
    attachment_reasons: Vec<SkillReasonCode>,
    rendered_preview: String,
    rendered_digest: String,
    estimated_bytes: u32,
    estimated_tokens: u32,
    requirements: Vec<SkillAuthoringRequirementSnapshot>,
    side_effects: SkillReasonCode,
}
impl SkillAuthoringDryRunSnapshot {
    pub fn check(&self) -> &SkillAuthoringCheckSnapshot {
        &self.check
    }
    pub fn attachment_reasons(&self) -> &[SkillReasonCode] {
        &self.attachment_reasons
    }
    pub fn rendered_preview(&self) -> &str {
        &self.rendered_preview
    }
    pub fn rendered_digest(&self) -> &str {
        &self.rendered_digest
    }
    pub fn estimated_bytes(&self) -> u32 {
        self.estimated_bytes
    }
    pub fn estimated_tokens(&self) -> u32 {
        self.estimated_tokens
    }
    pub fn requirements(&self) -> &[SkillAuthoringRequirementSnapshot] {
        &self.requirements
    }
    pub fn side_effects(&self) -> &SkillReasonCode {
        &self.side_effects
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAuthoringSnapshotSafetyError {
    pub field: &'static str,
}
impl std::fmt::Display for SkillAuthoringSnapshotSafetyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsafe skill authoring snapshot field: {}", self.field)
    }
}
impl std::error::Error for SkillAuthoringSnapshotSafetyError {}

fn safe_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}
fn validate_code(
    field: &'static str,
    value: &str,
) -> Result<(), SkillAuthoringSnapshotSafetyError> {
    if safe_code(value) {
        Ok(())
    } else {
        Err(SkillAuthoringSnapshotSafetyError { field })
    }
}
fn safe_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('/')
        && !value.contains('\\')
        && !value.contains(':')
        && value
            .split('/')
            .all(|x| !x.is_empty() && x != "." && x != "..")
}
fn contains_secret_like(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    [
        "api_key=",
        "access_token=",
        "refresh_token=",
        "secret=",
        "bearer ",
        "sk-",
    ]
    .iter()
    .any(|x| v.contains(x))
}
fn contains_absolute_path_like(value: &str) -> bool {
    value.split_whitespace().any(|token| {
        let token = token
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ')' | ']' | '}' | '"' | '\''));
        let bytes = token.as_bytes();
        token.starts_with('/')
            || token.starts_with(r"\\")
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/'))
    })
}
fn safe_message(value: &str) -> bool {
    if value.is_empty() || value.len() > 256 {
        return false;
    }
    !contains_secret_like(value)
}
fn safe_rendered_preview(value: &str) -> bool {
    !contains_secret_like(value) && !contains_absolute_path_like(value)
}
fn severity_rank(value: &SkillAuthoringSeverity) -> u8 {
    match value {
        SkillAuthoringSeverity::Error => 0,
        SkillAuthoringSeverity::Warning => 1,
        SkillAuthoringSeverity::Info => 2,
        SkillAuthoringSeverity::Unknown(_) => 3,
    }
}
fn bounded_preview(value: String) -> String {
    if value.len() <= 1024 {
        return value;
    }
    let mut end = 1021.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1
    }
    format!("{}…", &value[..end])
}

pub fn build_skill_authoring_check_snapshot(
    workspace_id: String,
    stable_name: String,
    catalog_fingerprint: String,
    issues: Vec<SkillAuthoringIssueInput>,
    next_action: SkillActionReasonCode,
) -> Result<SkillAuthoringCheckSnapshot, SkillAuthoringSnapshotSafetyError> {
    validate_code("workspace_id", &workspace_id)?;
    validate_code("stable_name", &stable_name)?;
    validate_code("catalog_fingerprint", &catalog_fingerprint)?;
    validate_code("next_action", next_action.as_str())?;
    let mut output = Vec::with_capacity(issues.len());
    for issue in issues {
        validate_code("issue_code", issue.code.as_str())?;
        validate_code("source_kind", issue.source_kind.as_str())?;
        validate_code("issue_action", issue.next_action.as_str())?;
        if issue
            .relative_source_path
            .as_deref()
            .is_some_and(|x| !safe_relative_path(x))
        {
            return Err(SkillAuthoringSnapshotSafetyError {
                field: "relative_source_path",
            });
        }
        if !safe_message(&issue.message) {
            return Err(SkillAuthoringSnapshotSafetyError { field: "message" });
        }
        output.push(SkillAuthoringIssueSnapshot {
            severity: issue.severity,
            code: issue.code,
            source_kind: issue.source_kind,
            relative_source_path: issue.relative_source_path,
            line: issue.line,
            column: issue.column,
            message: issue.message,
            next_action: issue.next_action,
        });
    }
    output.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| a.code.as_str().cmp(b.code.as_str()))
            .then_with(|| a.relative_source_path.cmp(&b.relative_source_path))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
    });
    let counts = SkillAuthoringIssueCounts {
        errors: output
            .iter()
            .filter(|x| matches!(x.severity, SkillAuthoringSeverity::Error))
            .count() as u32,
        warnings: output
            .iter()
            .filter(|x| matches!(x.severity, SkillAuthoringSeverity::Warning))
            .count() as u32,
        infos: output
            .iter()
            .filter(|x| matches!(x.severity, SkillAuthoringSeverity::Info))
            .count() as u32,
    };
    let posture = if counts.errors > 0 {
        SkillAuthoringPosture::Blocked
    } else if counts.warnings > 0 {
        SkillAuthoringPosture::Warnings
    } else {
        SkillAuthoringPosture::Pass
    };
    Ok(SkillAuthoringCheckSnapshot {
        workspace_id,
        stable_name,
        catalog_fingerprint,
        posture,
        issues: output,
        counts,
        next_action,
    })
}

pub fn build_skill_authoring_create_snapshot(
    workspace_id: String,
    stable_name: String,
    relative_package_path: String,
    posture: SkillAuthoringPosture,
    check: Option<SkillAuthoringCheckSnapshot>,
    failure_reason: Option<SkillReasonCode>,
    next_action: SkillActionReasonCode,
) -> Result<SkillAuthoringCreateSnapshot, SkillAuthoringSnapshotSafetyError> {
    validate_code("workspace_id", &workspace_id)?;
    validate_code("stable_name", &stable_name)?;
    if !safe_relative_path(&relative_package_path) {
        return Err(SkillAuthoringSnapshotSafetyError {
            field: "relative_package_path",
        });
    }
    validate_code("posture", posture.as_str())?;
    if let Some(reason) = &failure_reason {
        validate_code("failure_reason", reason.as_str())?;
    }
    validate_code("next_action", next_action.as_str())?;
    Ok(SkillAuthoringCreateSnapshot {
        workspace_id,
        stable_name,
        relative_package_path,
        posture,
        check,
        failure_reason,
        next_action,
    })
}
pub fn build_skill_authoring_dry_run_snapshot(
    check: SkillAuthoringCheckSnapshot,
    attachment_reasons: Vec<SkillReasonCode>,
    rendered_preview: String,
    rendered_digest: String,
    estimated_bytes: u32,
    estimated_tokens: u32,
    requirements: Vec<SkillAuthoringRequirementInput>,
) -> Result<SkillAuthoringDryRunSnapshot, SkillAuthoringSnapshotSafetyError> {
    for x in &attachment_reasons {
        validate_code("attachment_reason", x.as_str())?
    }
    validate_code("rendered_digest", &rendered_digest)?;
    if !safe_rendered_preview(&rendered_preview) {
        return Err(SkillAuthoringSnapshotSafetyError {
            field: "rendered_preview",
        });
    }
    let mut output = Vec::new();
    for x in requirements {
        validate_code("requirement_kind", &x.kind)?;
        validate_code("requirement_name", &x.name)?;
        output.push(SkillAuthoringRequirementSnapshot {
            kind: x.kind,
            name: x.name,
        })
    }
    Ok(SkillAuthoringDryRunSnapshot {
        check,
        attachment_reasons,
        rendered_preview: bounded_preview(rendered_preview),
        rendered_digest,
        estimated_bytes,
        estimated_tokens,
        requirements: output,
        side_effects: SkillReasonCode::AuthoringSideEffectsNone,
    })
}
