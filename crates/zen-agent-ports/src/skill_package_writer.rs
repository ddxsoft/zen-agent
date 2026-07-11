use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageWriteRequest {
    pub workspace_root: std::path::PathBuf,
    pub name: String,
    pub skill_md: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPackageWriteReceipt {
    pub relative_package_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillPackageWriteError {
    InvalidTarget,
    AlreadyExists,
    PublishFailed,
}

impl std::fmt::Display for SkillPackageWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidTarget => "skill package target is invalid",
            Self::AlreadyExists => "skill package already exists",
            Self::PublishFailed => "skill package publish failed",
        })
    }
}

impl std::error::Error for SkillPackageWriteError {}

#[async_trait]
pub trait SkillPackageWriterPort: Send + Sync {
    async fn create_new(
        &self,
        request: SkillPackageWriteRequest,
    ) -> Result<SkillPackageWriteReceipt, SkillPackageWriteError>;
}
