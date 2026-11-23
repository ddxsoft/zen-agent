use async_trait::async_trait;

use crate::extensions::service::ExtensionsRuntimeBoundary;

use super::RuntimeArchitecture;

#[async_trait]
impl ExtensionsRuntimeBoundary for RuntimeArchitecture {
    async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        RuntimeArchitecture::prepare_skill_use(self, request).await
    }

    async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        RuntimeArchitecture::confirm_skill_use(self, request).await
    }

    async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> std::result::Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        RuntimeArchitecture::preview_skill_for_session(self, request).await
    }

    async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::resolve_skill_attachment_proposal(self, request).await
    }

    async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::attach_session_skill_direct(self, request).await
    }

    async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::detach_session_skill(self, request).await
    }
}
