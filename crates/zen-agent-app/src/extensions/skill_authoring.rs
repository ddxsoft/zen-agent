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
fn valid_skill_name(value: &str) -> bool {
    let reserved = [".", "..", "con", "prn", "aux", "nul", "com1", "lpt1"];
    !value.is_empty()
        && value.len() <= MAX_SKILL_AUTHORING_NAME_BYTES
        && value == value.to_ascii_lowercase()
        && !reserved.contains(&value)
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
