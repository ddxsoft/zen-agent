use crate::error::ClientError;
use crate::mapping::{
    map_learning_intent_snapshot, map_skill_daily_plan_snapshot, missing_skill_daily_plan_field,
};
use crate::snapshots::{
    LearningIntentSnapshot, SessionSkillMutationSnapshot, SessionSkillStateSnapshot,
    SkillCandidateSnapshot, SkillCatalogExplainSnapshot, SkillCatalogProjectionSnapshot,
    SkillDailyPlanSnapshot, SkillPackageExplanationSnapshot, SkillPackageExportSnapshot,
    SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot, SkillPackageStateSnapshot,
    SkillPackageSummarySnapshot, SkillPreviewSnapshot, SkillRecommendationSnapshot,
    SkillRegistryEntrySnapshot,
};
use zen_agent_proto::control::{
    extension_control_client::ExtensionControlClient,
    learning_intent_control_client::LearningIntentControlClient, ListLearningIntentsRequest,
    PreviewSkillDailyPlanRequest as ProtoPreviewSkillDailyPlanRequest, ReviewLearningIntentRequest,
    RouteLearningIntentRequest,
};

pub async fn list_skill_catalog(
    endpoint: String,
    refresh: bool,
) -> Result<SkillCatalogProjectionSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .list_skill_catalog(refresh, None)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveSkillAttachmentProposalRequest {
    pub session_id: String,
    pub proposal_id: String,
    pub decision: String,
    pub expected_revision: u64,
    pub operator_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachSessionSkillRequest {
    pub session_id: String,
    pub skill_name: String,
    pub expected_revision: u64,
    pub operator_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachSessionSkillRequest {
    pub session_id: String,
    pub skill_name: String,
    pub expected_revision: u64,
    pub operator_source: String,
}

pub async fn resolve_skill_attachment_proposal(
    endpoint: String,
    request: ResolveSkillAttachmentProposalRequest,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .resolve_skill_attachment_proposal(request)
        .await
}

pub async fn attach_session_skill(
    endpoint: String,
    request: AttachSessionSkillRequest,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .attach_session_skill(request)
        .await
}

pub async fn detach_session_skill(
    endpoint: String,
    request: DetachSessionSkillRequest,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .detach_session_skill(request)
        .await
}

pub async fn get_session_skill_state(
    endpoint: String,
    session_id: String,
) -> Result<SessionSkillStateSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .get_session_skill_state(session_id)
        .await
}

pub async fn explain_skill_catalog(
    endpoint: String,
    skill_name: String,
    refresh: bool,
) -> Result<SkillCatalogExplainSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .explain_skill_catalog(skill_name, refresh, None)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecommendSkillsRequest {
    pub prompt_preview: String,
    pub session_id: Option<String>,
    pub active_skill_names: Vec<String>,
    pub limit: u32,
}

pub async fn recommend_skills(
    endpoint: String,
    request: RecommendSkillsRequest,
) -> Result<SkillRecommendationSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .recommend_skills(request, None)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSkillForSessionRequest {
    pub session_id: String,
    pub skill_name: String,
    pub intent_summary: Option<String>,
}

pub async fn preview_skill_for_session(
    endpoint: String,
    request: PreviewSkillForSessionRequest,
) -> Result<SkillPreviewSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .preview_skill_for_session(request)
        .await
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSkillDailyPlanRequest {
    pub workspace_id: String,
    pub focus_skill_name: Option<String>,
    pub prompt_preview: Option<String>,
    pub active_skill_names: Vec<String>,
    pub limit: u32,
}

pub async fn preview_skill_daily_plan(
    endpoint: String,
    request: PreviewSkillDailyPlanRequest,
) -> Result<SkillDailyPlanSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .preview_skill_daily_plan(ProtoPreviewSkillDailyPlanRequest {
            workspace_id: request.workspace_id,
            focus_skill_name: request.focus_skill_name,
            prompt_preview: request.prompt_preview,
            active_skill_names: request.active_skill_names,
            limit: request.limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_skill_daily_plan_snapshot(
        reply
            .snapshot
            .ok_or_else(|| missing_skill_daily_plan_field("snapshot"))?,
    )
}
pub async fn list_skill_packages(
    endpoint: String,
) -> Result<Vec<SkillPackageSummarySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .list_skill_packages(None)
        .await
}

pub async fn inspect_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageInspectSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .inspect_skill_package(skill_name)
        .await
}

pub async fn view_skill_package_file(
    endpoint: String,
    skill_name: String,
    relative_path: String,
) -> Result<SkillPackageFileViewSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .view_skill_package_file(skill_name, relative_path)
        .await
}

pub async fn set_skill_package_state(
    endpoint: String,
    skill_name: String,
    runtime_state: String,
    disabled_reason: String,
) -> Result<SkillPackageStateSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .set_skill_package_state(skill_name, runtime_state, disabled_reason, None)
        .await
}

pub async fn explain_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageExplanationSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .explain_skill_package(skill_name)
        .await
}

pub async fn list_skill_candidates(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillCandidateSnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .list_skill_candidates(state, limit)
        .await
}

pub async fn get_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .get_skill_candidate(skill_candidate_id)
        .await
}

pub async fn review_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
    decision: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .review_skill_candidate(skill_candidate_id, decision, operator_note)
        .await
}

pub async fn list_learning_intents(
    endpoint: String,
    state_filter: Option<String>,
    limit: usize,
) -> Result<Vec<LearningIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut learning = LearningIntentControlClient::new(channel);
    let reply = learning
        .list_learning_intents(ListLearningIntentsRequest {
            workspace_id: String::new(),
            state_filter: state_filter.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .intents
        .into_iter()
        .map(map_learning_intent_snapshot)
        .collect())
}

pub async fn review_learning_intent(
    endpoint: String,
    learning_intent_id: String,
    decision: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<LearningIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut learning = LearningIntentControlClient::new(channel);
    let reply = learning
        .review_learning_intent(ReviewLearningIntentRequest {
            learning_intent_id,
            decision,
            reviewed_by,
            review_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_learning_intent_snapshot))
}

pub async fn route_learning_intent(
    endpoint: String,
    learning_intent_id: String,
    operator_id: String,
    route_note: String,
) -> Result<Option<LearningIntentSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut learning = LearningIntentControlClient::new(channel);
    let reply = learning
        .route_learning_intent(RouteLearningIntentRequest {
            learning_intent_id,
            operator_id,
            route_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.intent.map(map_learning_intent_snapshot))
}

pub async fn import_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .import_skill_candidate(skill_candidate_id, operator_note)
        .await
}

pub async fn import_skill_package(
    endpoint: String,
    skill_name: String,
    operator_note: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .import_skill_package(skill_name, operator_note)
        .await
}

pub async fn export_skill_package(
    endpoint: String,
    skill_registry_entry_id: String,
    target_package_dir: Option<String>,
    overwrite: bool,
    operator_note: String,
) -> Result<Option<SkillPackageExportSnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .export_skill_package(
            skill_registry_entry_id,
            target_package_dir,
            overwrite,
            operator_note,
        )
        .await
}

pub async fn list_skill_registry_entries(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .list_skill_registry_entries(state.unwrap_or_default(), limit as u32)
        .await
}

pub async fn activate_skill_version(
    endpoint: String,
    skill_registry_entry_id: String,
    skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .activate_skill_version(skill_registry_entry_id, skill_version_id)
        .await
}

pub async fn disable_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .disable_skill_registry_entry(skill_registry_entry_id)
        .await
}

pub async fn retire_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .retire_skill_registry_entry(skill_registry_entry_id)
        .await
}

pub async fn rollback_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
    target_skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .rollback_skill_registry_entry(skill_registry_entry_id, target_skill_version_id)
        .await
}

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

pub async fn create_skill_package(
    endpoint: String,
    request: CreateSkillPackageRequest,
) -> Result<crate::snapshots::SkillAuthoringCreateSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .create_skill_package(request)
        .await
}

pub async fn check_skill_package(
    endpoint: String,
    request: CheckSkillPackageRequest,
) -> Result<crate::snapshots::SkillAuthoringCheckSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .check_skill_package(request)
        .await
}

pub async fn dry_run_skill_package(
    endpoint: String,
    request: DryRunSkillPackageRequest,
) -> Result<crate::snapshots::SkillAuthoringDryRunSnapshot, ClientError> {
    crate::SkillClient::connect(&endpoint)
        .await?
        .dry_run_skill_package(request)
        .await
}
