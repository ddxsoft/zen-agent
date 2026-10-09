use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    CoderDiffPreview, CoderMutationOutcome, CoderMutationPreview, ReadonlyGitDiffScope,
    ReadonlyGitOutputSummary, ReadonlyGitQueryKind, ReadonlyGitQueryOutput,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewEditRequest {
    pub workspace_root: String,
    pub path: String,
    pub expected_hash: Option<String>,
    pub old_text: String,
    pub new_text: String,
    pub create_if_missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewPatchRequest {
    pub workspace_root: String,
    pub patch: String,
    pub expected_files: Vec<String>,
    pub apply_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyApprovedMutationRequest {
    pub preview_id: String,
    pub approval_id: String,
    pub workspace_root: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsePatchRequest {
    pub workspace_root: String,
    pub patch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadonlyGitRequest {
    pub workspace_root: String,
    pub working_directory: String,
    pub query_kind: ReadonlyGitQueryKind,
    pub ref_name: Option<String>,
    pub pathspecs: Vec<String>,
    pub max_output_bytes: u64,
    pub include_branch: bool,
    pub max_count: u32,
    pub scope: ReadonlyGitDiffScope,
}

#[async_trait]
pub trait CoderMutationPort: Send + Sync {
    async fn preview_edit(&self, request: PreviewEditRequest) -> Result<CoderMutationPreview>;

    async fn preview_patch(&self, request: PreviewPatchRequest) -> Result<CoderMutationPreview>;

    async fn apply_approved_mutation(
        &self,
        request: ApplyApprovedMutationRequest,
    ) -> Result<CoderMutationOutcome>;
}

#[async_trait]
pub trait PatchParserPort: Send + Sync {
    async fn parse_patch(&self, request: ParsePatchRequest) -> Result<CoderDiffPreview>;
}

#[async_trait]
pub trait ReadonlyGitPort: Send + Sync {
    async fn query(&self, request: ReadonlyGitRequest) -> Result<ReadonlyGitOutputSummary>;
    async fn query_output(&self, _request: ReadonlyGitRequest) -> Result<ReadonlyGitQueryOutput> {
        anyhow::bail!("sandbox.backend_unavailable")
    }
}
