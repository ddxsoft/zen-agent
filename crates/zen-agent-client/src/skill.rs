use crate::error::ClientError;
use crate::mapping::{
    map_learning_intent_snapshot, map_session_skill_mutation_snapshot,
    map_session_skill_state_snapshot, map_skill_candidate_snapshot,
    map_skill_catalog_explain_snapshot, map_skill_catalog_projection_snapshot,
    map_skill_daily_plan_snapshot, map_skill_package_explanation_snapshot,
    map_skill_package_export_snapshot, map_skill_package_file_view_snapshot,
    map_skill_package_inspect_snapshot, map_skill_package_state_snapshot,
    map_skill_package_summary_snapshot, map_skill_preview_snapshot,
    map_skill_recommendation_snapshot, map_skill_registry_entry_snapshot,
    missing_skill_daily_plan_field,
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
    learning_intent_control_client::LearningIntentControlClient,
    skill_candidate_control_client::SkillCandidateControlClient,
    skill_lifecycle_control_client::SkillLifecycleControlClient, ActivateSkillVersionRequest,
    AttachSessionSkillRequest as ProtoAttachSessionSkillRequest,
    DetachSessionSkillRequest as ProtoDetachSessionSkillRequest, DisableSkillRegistryEntryRequest,
    ExplainSkillCatalogRequest, ExplainSkillPackageRequest, ExportSkillPackageRequest,
    GetSessionSkillStateRequest as ProtoGetSessionSkillStateRequest, GetSkillCandidateRequest,
    ImportSkillCandidateRequest, ImportSkillPackageRequest, InspectSkillPackageRequest,
    ListLearningIntentsRequest, ListSkillCandidatesRequest, ListSkillCatalogRequest,
    ListSkillPackagesRequest, ListSkillRegistryEntriesRequest,
    PreviewSkillDailyPlanRequest as ProtoPreviewSkillDailyPlanRequest,
    PreviewSkillForSessionRequest as ProtoPreviewSkillForSessionRequest,
    RecommendSkillsRequest as ProtoRecommendSkillsRequest,
    ResolveSkillAttachmentProposalRequest as ProtoResolveSkillAttachmentProposalRequest,
    RetireSkillRegistryEntryRequest, ReviewLearningIntentRequest, ReviewSkillCandidateRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentRequest, SetSkillPackageStateRequest,
    ViewSkillPackageFileRequest,
};

pub async fn list_skill_catalog(
    endpoint: String,
    refresh: bool,
) -> Result<SkillCatalogProjectionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_skill_catalog(ListSkillCatalogRequest {
            refresh,
            workspace_id: None,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_skill_catalog_projection_snapshot(reply.projection.ok_or_else(|| {
        ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "projection missing from skill catalog response".to_owned(),
        }
    })?)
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .resolve_skill_attachment_proposal(ProtoResolveSkillAttachmentProposalRequest {
            session_id: request.session_id,
            proposal_id: request.proposal_id,
            decision: request.decision,
            expected_revision: request.expected_revision,
            operator_source: request.operator_source,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from session skill mutation response".to_owned(),
    })?)
}

pub async fn attach_session_skill(
    endpoint: String,
    request: AttachSessionSkillRequest,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .attach_session_skill(ProtoAttachSessionSkillRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            expected_revision: request.expected_revision,
            operator_source: request.operator_source,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from session skill attach response".to_owned(),
    })?)
}

pub async fn detach_session_skill(
    endpoint: String,
    request: DetachSessionSkillRequest,
) -> Result<SessionSkillMutationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .detach_session_skill(ProtoDetachSessionSkillRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            expected_revision: request.expected_revision,
            operator_source: request.operator_source,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_session_skill_mutation_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from session skill detach response".to_owned(),
    })?)
}

pub async fn get_session_skill_state(
    endpoint: String,
    session_id: String,
) -> Result<SessionSkillStateSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .get_session_skill_state(ProtoGetSessionSkillStateRequest { session_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_session_skill_state_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from session skill state response".to_owned(),
    })?)
}

pub async fn explain_skill_catalog(
    endpoint: String,
    skill_name: String,
    refresh: bool,
) -> Result<SkillCatalogExplainSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .explain_skill_catalog(ExplainSkillCatalogRequest {
            skill_name,
            refresh,
            workspace_id: None,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_skill_catalog_explain_snapshot(reply)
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .recommend_skills(ProtoRecommendSkillsRequest {
            prompt_preview: request.prompt_preview,
            session_id: request.session_id,
            active_skill_names: request.active_skill_names,
            limit: request.limit,
            workspace_id: None,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_skill_recommendation_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from skill recommendation response".to_owned(),
    })?)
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .preview_skill_for_session(ProtoPreviewSkillForSessionRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            intent_summary: request.intent_summary,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    map_skill_preview_snapshot(reply.snapshot.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "snapshot missing from skill preview response".to_owned(),
    })?)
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_skill_packages(ListSkillPackagesRequest { workspace_id: None })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .packages
        .into_iter()
        .map(map_skill_package_summary_snapshot)
        .collect())
}

pub async fn inspect_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageInspectSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .inspect_skill_package(InspectSkillPackageRequest { skill_name })
        .await
        .map_err(crate::connect::map_status)?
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
    endpoint: String,
    skill_name: String,
    relative_path: String,
) -> Result<SkillPackageFileViewSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .view_skill_package_file(ViewSkillPackageFileRequest {
            skill_name,
            relative_path,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_skill_package_file_view_snapshot(reply))
}

pub async fn set_skill_package_state(
    endpoint: String,
    skill_name: String,
    runtime_state: String,
    disabled_reason: String,
) -> Result<SkillPackageStateSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .set_skill_package_state(SetSkillPackageStateRequest {
            skill_name,
            runtime_state,
            disabled_reason,
            workspace_id: None,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_skill_package_state_snapshot(reply))
}

pub async fn explain_skill_package(
    endpoint: String,
    skill_name: String,
) -> Result<SkillPackageExplanationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .explain_skill_package(ExplainSkillPackageRequest { skill_name })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_skill_package_explanation_snapshot(reply))
}

pub async fn list_skill_candidates(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillCandidateSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut skill_candidates = SkillCandidateControlClient::new(channel);
    let reply = skill_candidates
        .list_skill_candidates(ListSkillCandidatesRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .candidates
        .into_iter()
        .map(map_skill_candidate_snapshot)
        .collect())
}

pub async fn get_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut skill_candidates = SkillCandidateControlClient::new(channel);
    let reply = skill_candidates
        .get_skill_candidate(GetSkillCandidateRequest { skill_candidate_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.candidate.map(map_skill_candidate_snapshot))
}

pub async fn review_skill_candidate(
    endpoint: String,
    skill_candidate_id: String,
    decision: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut skill_candidates = SkillCandidateControlClient::new(channel);
    let reply = skill_candidates
        .review_skill_candidate(ReviewSkillCandidateRequest {
            skill_candidate_id,
            decision,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.candidate.map(map_skill_candidate_snapshot))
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .import_skill_candidate(ImportSkillCandidateRequest {
            skill_candidate_id,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn import_skill_package(
    endpoint: String,
    skill_name: String,
    operator_note: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .import_skill_package(ImportSkillPackageRequest {
            skill_name,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn export_skill_package(
    endpoint: String,
    skill_registry_entry_id: String,
    target_package_dir: Option<String>,
    overwrite: bool,
    operator_note: String,
) -> Result<Option<SkillPackageExportSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .export_skill_package(ExportSkillPackageRequest {
            skill_registry_entry_id,
            target_package_dir: target_package_dir.unwrap_or_default(),
            overwrite,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.export.map(map_skill_package_export_snapshot))
}

pub async fn list_skill_registry_entries(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .list_skill_registry_entries(ListSkillRegistryEntriesRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_skill_registry_entry_snapshot)
        .collect())
}

pub async fn activate_skill_version(
    endpoint: String,
    skill_registry_entry_id: String,
    skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .activate_skill_version(ActivateSkillVersionRequest {
            skill_registry_entry_id,
            skill_version_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn disable_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .disable_skill_registry_entry(DisableSkillRegistryEntryRequest {
            skill_registry_entry_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn retire_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .retire_skill_registry_entry(RetireSkillRegistryEntryRequest {
            skill_registry_entry_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
}

pub async fn rollback_skill_registry_entry(
    endpoint: String,
    skill_registry_entry_id: String,
    target_skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut lifecycle = SkillLifecycleControlClient::new(channel);
    let reply = lifecycle
        .rollback_skill_registry_entry(RollbackSkillRegistryEntryRequest {
            skill_registry_entry_id,
            target_skill_version_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_skill_registry_entry_snapshot))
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
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .create_skill_package(zen_agent_proto::control::CreateSkillPackageRequest {
            workspace_id: request.workspace_id,
            name: request.name,
            description: request.description,
            category: request.category,
            tags: request.tags,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    crate::mapping::map_skill_authoring_create_snapshot(
        reply
            .snapshot
            .ok_or_else(|| crate::mapping::missing_skill_authoring_field("create.snapshot"))?,
    )
}

pub async fn check_skill_package(
    endpoint: String,
    request: CheckSkillPackageRequest,
) -> Result<crate::snapshots::SkillAuthoringCheckSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .check_skill_package(zen_agent_proto::control::CheckSkillPackageRequest {
            workspace_id: request.workspace_id,
            name: request.name,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    crate::mapping::map_skill_authoring_check_snapshot(
        reply
            .snapshot
            .ok_or_else(|| crate::mapping::missing_skill_authoring_field("check.snapshot"))?,
    )
}

pub async fn dry_run_skill_package(
    endpoint: String,
    request: DryRunSkillPackageRequest,
) -> Result<crate::snapshots::SkillAuthoringDryRunSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .dry_run_skill_package(zen_agent_proto::control::DryRunSkillPackageRequest {
            workspace_id: request.workspace_id,
            name: request.name,
            fixture_prompt: request.fixture_prompt,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    crate::mapping::map_skill_authoring_dry_run_snapshot(
        reply
            .snapshot
            .ok_or_else(|| crate::mapping::missing_skill_authoring_field("dry_run.snapshot"))?,
    )
}
