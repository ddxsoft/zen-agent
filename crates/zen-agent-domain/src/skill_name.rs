use std::fmt;

use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

pub const MAX_SKILL_NAME_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillNameError {
    Empty,
    TooLong {
        max_bytes: usize,
        actual_bytes: usize,
    },
    InvalidCharacters,
    InvalidDotPlacement,
}

impl fmt::Display for SkillNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("skill name must not be empty"),
            Self::TooLong {
                max_bytes,
                actual_bytes,
            } => write!(
                f,
                "skill name exceeds {max_bytes} bytes (got {actual_bytes})"
            ),
            Self::InvalidCharacters => write!(
                f,
                "skill name must be 1-{MAX_SKILL_NAME_BYTES} ASCII alnum, dash, underscore, or dot characters"
            ),
            Self::InvalidDotPlacement => {
                f.write_str("skill name must not start or end with '.' or contain '..'")
            }
        }
    }
}

impl std::error::Error for SkillNameError {}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkillName(String);

impl SkillName {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, SkillNameError> {
        let normalized = value.as_ref().trim().to_ascii_lowercase();
        Self::validate_name_characters(&normalized)?;
        if normalized.starts_with('.') || normalized.ends_with('.') || normalized.contains("..") {
            return Err(SkillNameError::InvalidDotPlacement);
        }
        Ok(Self(normalized))
    }

    pub(crate) fn validate_name_characters(normalized: &str) -> Result<(), SkillNameError> {
        if normalized.is_empty() {
            return Err(SkillNameError::Empty);
        }
        if normalized.len() > MAX_SKILL_NAME_BYTES {
            return Err(SkillNameError::TooLong {
                max_bytes: MAX_SKILL_NAME_BYTES,
                actual_bytes: normalized.len(),
            });
        }
        if !normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(SkillNameError::InvalidCharacters);
        }
        Ok(())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }

    /// Single-segment safe directory slug for package creation/export.
    pub fn directory_slug(&self) -> String {
        let stripped = self.0.strip_prefix("skill.").unwrap_or(&self.0);
        let slug: String = stripped
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let trimmed = slug.trim_matches(['-', '_']);
        if trimmed.is_empty() {
            "skill".to_owned()
        } else {
            trimmed.to_owned()
        }
    }
}

impl fmt::Display for SkillName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AsRef<str> for SkillName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<SkillName> for String {
    fn from(value: SkillName) -> Self {
        value.0
    }
}

impl TryFrom<String> for SkillName {
    type Error = SkillNameError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl Serialize for SkillName {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SkillName {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::parse(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}
