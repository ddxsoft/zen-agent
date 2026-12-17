mod governance;

use crate::auth::AuthenticatedChannel;
use crate::error::ClientError;
use crate::mapping::{
    map_session_skill_mutation_snapshot, map_session_skill_state_snapshot,
    map_skill_catalog_explain_snapshot, map_skill_catalog_projection_snapshot,
    map_skill_daily_plan_snapshot, map_skill_package_explanation_snapshot,
    map_skill_package_file_view_snapshot, map_skill_package_inspect_snapshot,
    map_skill_package_state_snapshot, map_skill_package_summary_snapshot,
    map_skill_preview_snapshot, map_skill_recommendation_snapshot,
    map_skill_registry_entry_snapshot, missing_skill_daily_plan_field,
};
use crate::skill::{
    AttachSessionSkillRequest, DetachSessionSkillRequest, PreviewSkillDailyPlanRequest,
    PreviewSkillForSessionRequest, RecommendSkillsRequest, ResolveSkillAttachmentProposalRequest,
};
use crate::skill_usage::{
    ConfirmSkillUseRequest, GetSkillUsageRequest, PrepareSkillUseRequest,
    SessionSkillUsageSnapshot, SkillUseMutationSnapshot, SkillUseReviewSnapshot,
};
use crate::snapshots::{
    SessionSkillMutationSnapshot, SessionSkillStateSnapshot, SkillCatalogExplainSnapshot,
    SkillCatalogProjectionSnapshot, SkillDailyPlanSnapshot, SkillPackageExplanationSnapshot,
    SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot, SkillPackageStateSnapshot,
    SkillPackageSummarySnapshot, SkillPreviewSnapshot, SkillRecommendationSnapshot,
    SkillRegistryEntrySnapshot,
};
use zen_agent_proto::control as wire;
use zen_agent_proto::control::skill_control_client::SkillControlClient;

/// Reusable channel-backed client for the unified `SkillControl` gRPC service.
#[derive(Debug, Clone)]
pub struct SkillClient {
    channel: AuthenticatedChannel,
}

impl SkillClient {
    pub fn from_channel(channel: AuthenticatedChannel) -> Self {
        Self { channel }
    }

    pub async fn connect(endpoint: &str) -> Result<Self, ClientError> {
        let channel = crate::connect_channel(endpoint).await?;
        Ok(Self { channel })
    }

    fn rpc(&self) -> SkillControlClient<AuthenticatedChannel> {
        SkillControlClient::new(self.channel.clone())
    }

    pub async fn list_skill_catalog(
        &self,
        refresh: bool,
        workspace_id: Option<String>,
    ) -> Result<SkillCatalogProjectionSnapshot, ClientError> {
        let reply = self
            .rpc()
            .list_skill_catalog(wire::ListSkillCatalogRequest {
                refresh,
                workspace_id,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_catalog_projection_snapshot(reply.projection.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "projection missing from skill catalog response".to_owned(),
            }
        })?)
    }

    pub async fn explain_skill_catalog(
        &self,
        skill_name: String,
        refresh: bool,
        workspace_id: Option<String>,
    ) -> Result<SkillCatalogExplainSnapshot, ClientError> {
        let reply = self
            .rpc()
            .explain_skill_catalog(wire::ExplainSkillCatalogRequest {
                skill_name,
                refresh,
                workspace_id,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_catalog_explain_snapshot(reply)
    }

    pub async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
        workspace_id: Option<String>,
    ) -> Result<SkillRecommendationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .recommend_skills(wire::RecommendSkillsRequest {
                prompt_preview: request.prompt_preview,
                session_id: request.session_id,
                active_skill_names: request.active_skill_names,
                limit: request.limit,
                workspace_id,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_recommendation_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "snapshot missing from skill recommendation response".to_owned(),
        })?)
    }

    pub async fn get_skill_usage(
        &self,
        request: GetSkillUsageRequest,
    ) -> Result<SessionSkillUsageSnapshot, ClientError> {
        if !(1..=100).contains(&request.page_size) {
            return Err(ClientError::RpcFailed {
                code: "INVALID_ARGUMENT".to_owned(),
                message: "invalid skill usage page size".to_owned(),
            });
        }
        let expected_session = request.session_id.clone();
        let reply = self
            .rpc()
            .get_skill_usage(wire::GetSkillUsageRequest {
                session_id: request.session_id,
                workspace_id: request.workspace_id,
                page_size: request.page_size,
                page_token: request.page_token,
                refresh: request.refresh,
                daily_plan: None,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        let snapshot = SessionSkillUsageSnapshot::try_from(reply)?;
        if let Some(session_id) = expected_session {
            if snapshot.session_id != session_id {
                return Err(ClientError::RpcFailed {
                    code: "INVALID_RESPONSE".to_owned(),
                    message: "skill usage response binding mismatch".to_owned(),
                });
            }
        }
        Ok(snapshot)
    }

    pub async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot, ClientError> {
        let reply = self
            .rpc()
            .get_skill_usage(wire::GetSkillUsageRequest {
                workspace_id: Some(request.workspace_id),
                daily_plan: Some(wire::SkillDailyPlanQuery {
                    focus_skill_name: request.focus_skill_name,
                    prompt_preview: request.prompt_preview,
                    active_skill_names: request.active_skill_names,
                    limit: request.limit,
                }),
                ..Default::default()
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_daily_plan_snapshot(
            reply
                .daily_plan
                .ok_or_else(|| missing_skill_daily_plan_field("snapshot"))?,
        )
    }

    pub async fn prepare_skill_use(
        &self,
        request: PrepareSkillUseRequest,
    ) -> Result<SkillUseReviewSnapshot, ClientError> {
        let session_id = request.session_id.clone();
        let skill_name = request.skill_name.clone();
        let reply = self
            .rpc()
            .prepare_skill_use(wire::PrepareSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                operator_source: request.operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        let snapshot = SkillUseReviewSnapshot::try_from(reply)?;
        if snapshot.session_id != session_id || snapshot.skill_name != skill_name {
            return Err(ClientError::RpcFailed {
                code: "INVALID_RESPONSE".to_owned(),
                message: "skill usage response binding mismatch".to_owned(),
            });
        }
        Ok(snapshot)
    }

    pub async fn confirm_skill_use(
        &self,
        request: ConfirmSkillUseRequest,
    ) -> Result<SkillUseMutationSnapshot, ClientError> {
        let session_id = request.session_id.clone();
        let skill_name = request.skill_name.clone();
        let reply = self
            .rpc()
            .confirm_skill_use(wire::ConfirmSkillUseRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                proposal_id: request.proposal_id,
                expected_revision: request.expected_revision,
                operator_source: request.operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        let snapshot = SkillUseMutationSnapshot::try_from(reply)?;
        if snapshot.session_id != session_id || snapshot.skill_name != skill_name {
            return Err(ClientError::RpcFailed {
                code: "INVALID_RESPONSE".to_owned(),
                message: "skill usage response binding mismatch".to_owned(),
            });
        }
        Ok(snapshot)
    }

    pub async fn preview_skill_for_session(
        &self,
        request: PreviewSkillForSessionRequest,
    ) -> Result<SkillPreviewSnapshot, ClientError> {
        let reply = self
            .rpc()
            .preview_skill_for_session(wire::PreviewSkillForSessionRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                intent_summary: request.intent_summary,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_preview_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "snapshot missing from skill preview response".to_owned(),
        })?)
    }

    pub async fn resolve_skill_attachment_proposal(
        &self,
        request: ResolveSkillAttachmentProposalRequest,
    ) -> Result<SessionSkillMutationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .resolve_skill_attachment_proposal(wire::ResolveSkillAttachmentProposalRequest {
                session_id: request.session_id,
                proposal_id: request.proposal_id,
                decision: wire::SkillProposalDecisionKind::from_code(
                    &request.decision.to_ascii_lowercase(),
                )
                .unwrap_or_default() as i32,
                expected_revision: request.expected_revision,
                operator_source: request.operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "snapshot missing from session skill proposal resolution response"
                    .to_owned(),
            }
        })?)
    }

    pub async fn attach_session_skill(
        &self,
        request: AttachSessionSkillRequest,
    ) -> Result<SessionSkillMutationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .attach_session_skill(wire::AttachSessionSkillRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: request.operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "snapshot missing from attach session skill response".to_owned(),
            }
        })?)
    }

    pub async fn detach_session_skill(
        &self,
        request: DetachSessionSkillRequest,
    ) -> Result<SessionSkillMutationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .detach_session_skill(wire::DetachSessionSkillRequest {
                session_id: request.session_id,
                skill_name: request.skill_name,
                expected_revision: request.expected_revision,
                operator_source: request.operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "snapshot missing from detach session skill response".to_owned(),
            }
        })?)
    }

    pub async fn get_session_skill_state(
        &self,
        session_id: String,
    ) -> Result<SessionSkillStateSnapshot, ClientError> {
        let reply = self
            .rpc()
            .get_session_skill_state(wire::GetSessionSkillStateRequest { session_id })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_session_skill_state_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "snapshot missing from session skill state response".to_owned(),
        })?)
    }

    pub async fn set_session_skill_stage(
        &self,
        session_id: String,
        stage: Option<String>,
        expected_revision: u64,
        operator_source: String,
    ) -> Result<SessionSkillMutationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .set_session_skill_stage(wire::SetSessionSkillStageRequest {
                session_id,
                stage,
                expected_revision,
                operator_source,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "snapshot missing from set session skill stage response".to_owned(),
            }
        })?)
    }

    pub async fn list_skill_packages(
        &self,
        workspace_id: Option<String>,
    ) -> Result<Vec<SkillPackageSummarySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .list_skill_packages(wire::ListSkillPackagesRequest { workspace_id })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(reply
            .packages
            .into_iter()
            .map(map_skill_package_summary_snapshot)
            .collect())
    }

    pub async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot, ClientError> {
        let reply = self
            .rpc()
            .inspect_skill_package(wire::InspectSkillPackageRequest { skill_name })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        reply
            .package
            .map(map_skill_package_inspect_snapshot)
            .ok_or_else(|| ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "skill package not found".to_owned(),
            })
    }

    pub async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot, ClientError> {
        let reply = self
            .rpc()
            .view_skill_package_file(wire::ViewSkillPackageFileRequest {
                skill_name,
                relative_path,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(map_skill_package_file_view_snapshot(reply))
    }

    pub async fn set_skill_package_state(
        &self,
        skill_name: String,
        runtime_state: String,
        disabled_reason: String,
        workspace_id: Option<String>,
    ) -> Result<SkillPackageStateSnapshot, ClientError> {
        let reply = self
            .rpc()
            .set_skill_package_state(wire::SetSkillPackageStateRequest {
                skill_name,
                runtime_state: wire::SkillRuntimeStateKind::from_code(
                    &runtime_state.to_ascii_lowercase(),
                )
                .unwrap_or_default() as i32,
                disabled_reason,
                workspace_id,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(map_skill_package_state_snapshot(reply))
    }

    pub async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot, ClientError> {
        let reply = self
            .rpc()
            .explain_skill_package(wire::ExplainSkillPackageRequest { skill_name })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(map_skill_package_explanation_snapshot(reply))
    }

    pub async fn list_skill_registry_entries(
        &self,
        state: String,
        limit: u32,
    ) -> Result<Vec<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .list_skill_registry_entries(wire::ListSkillRegistryEntriesRequest { state, limit })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(reply
            .entries
            .into_iter()
            .map(map_skill_registry_entry_snapshot)
            .collect())
    }
}
