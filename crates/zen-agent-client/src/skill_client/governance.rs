use super::SkillClient;
use crate::error::ClientError;
use crate::mapping::{
    map_skill_candidate_snapshot, map_skill_package_export_snapshot,
    map_skill_registry_entry_snapshot,
};
use crate::skill::{
    CheckSkillPackageRequest, CreateSkillPackageRequest, DryRunSkillPackageRequest,
};
use crate::skill_effectiveness::{
    map_skill_effectiveness_feedback_snapshot, missing_skill_effectiveness_field,
    GetSkillEffectivenessFeedbackRequest, RecordExplicitSkillFeedbackRequest,
    RecordExplicitSkillFeedbackSnapshot, SkillEffectivenessFeedbackSnapshot,
};
use crate::snapshots::{
    SkillCandidateSnapshot, SkillPackageExportSnapshot, SkillRegistryEntrySnapshot,
};
use zen_agent_proto::control as wire;

impl SkillClient {
    pub async fn list_skill_candidates(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<SkillCandidateSnapshot>, ClientError> {
        let reply = self
            .rpc()
            .list_skill_candidates(wire::ListSkillCandidatesRequest {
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
        &self,
        skill_candidate_id: String,
    ) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
        let reply = self
            .rpc()
            .get_skill_candidate(wire::GetSkillCandidateRequest { skill_candidate_id })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.candidate.map(map_skill_candidate_snapshot))
    }

    pub async fn review_skill_candidate(
        &self,
        skill_candidate_id: String,
        decision: String,
        operator_note: String,
    ) -> Result<Option<SkillCandidateSnapshot>, ClientError> {
        let reply = self
            .rpc()
            .review_skill_candidate(wire::ReviewSkillCandidateRequest {
                skill_candidate_id,
                decision,
                operator_note,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.candidate.map(map_skill_candidate_snapshot))
    }

    pub async fn import_skill_candidate(
        &self,
        skill_candidate_id: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .import_skill_candidate(wire::ImportSkillCandidateRequest {
                skill_candidate_id,
                operator_note,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn import_skill_package(
        &self,
        skill_name: String,
        operator_note: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .import_skill_package(wire::ImportSkillPackageRequest {
                skill_name,
                operator_note,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn export_skill_package(
        &self,
        skill_registry_entry_id: String,
        target_package_dir: Option<String>,
        overwrite: bool,
        operator_note: String,
    ) -> Result<Option<SkillPackageExportSnapshot>, ClientError> {
        let reply = self
            .rpc()
            .export_skill_package(wire::ExportSkillPackageRequest {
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

    pub async fn activate_skill_version(
        &self,
        skill_registry_entry_id: String,
        skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .activate_skill_version(wire::ActivateSkillVersionRequest {
                skill_registry_entry_id,
                skill_version_id,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn disable_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .disable_skill_registry_entry(wire::DisableSkillRegistryEntryRequest {
                skill_registry_entry_id,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn retire_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .retire_skill_registry_entry(wire::RetireSkillRegistryEntryRequest {
                skill_registry_entry_id,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn rollback_skill_registry_entry(
        &self,
        skill_registry_entry_id: String,
        target_skill_version_id: String,
    ) -> Result<Option<SkillRegistryEntrySnapshot>, ClientError> {
        let reply = self
            .rpc()
            .rollback_skill_registry_entry(wire::RollbackSkillRegistryEntryRequest {
                skill_registry_entry_id,
                target_skill_version_id,
            })
            .await
            .map_err(crate::connect::map_status)?
            .into_inner();
        Ok(reply.entry.map(map_skill_registry_entry_snapshot))
    }

    pub async fn create_skill_package(
        &self,
        request: CreateSkillPackageRequest,
    ) -> Result<crate::snapshots::SkillAuthoringCreateSnapshot, ClientError> {
        let reply = self
            .rpc()
            .create_skill_package(wire::CreateSkillPackageRequest {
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
        &self,
        request: CheckSkillPackageRequest,
    ) -> Result<crate::snapshots::SkillAuthoringCheckSnapshot, ClientError> {
        let reply = self
            .rpc()
            .check_skill_package(wire::CheckSkillPackageRequest {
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
        &self,
        request: DryRunSkillPackageRequest,
    ) -> Result<crate::snapshots::SkillAuthoringDryRunSnapshot, ClientError> {
        let reply = self
            .rpc()
            .dry_run_skill_package(wire::DryRunSkillPackageRequest {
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

    pub async fn record_explicit_skill_feedback(
        &self,
        request: RecordExplicitSkillFeedbackRequest,
    ) -> Result<RecordExplicitSkillFeedbackSnapshot, ClientError> {
        let reply = self
            .rpc()
            .record_explicit_skill_feedback(wire::RecordExplicitSkillFeedbackRequest {
                workspace_id: request.workspace_id,
                request_id: request.request_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
                session_id: request.session_id,
                task_id: request.task_id,
                choice: request.choice.as_wire().to_owned(),
                occurred_at: request.occurred_at,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        Ok(RecordExplicitSkillFeedbackSnapshot {
            status: reply.status,
            stable_snapshot: map_skill_effectiveness_feedback_snapshot(
                reply.stable_snapshot.ok_or_else(|| {
                    missing_skill_effectiveness_field(
                        "record_explicit_skill_feedback.stable_snapshot",
                    )
                })?,
                "record_explicit_skill_feedback.stable_snapshot",
            )?,
            version_snapshot: reply
                .version_snapshot
                .map(|snapshot| {
                    map_skill_effectiveness_feedback_snapshot(
                        snapshot,
                        "record_explicit_skill_feedback.version_snapshot",
                    )
                })
                .transpose()?,
        })
    }

    pub async fn get_skill_effectiveness_feedback(
        &self,
        request: GetSkillEffectivenessFeedbackRequest,
    ) -> Result<SkillEffectivenessFeedbackSnapshot, ClientError> {
        let reply = self
            .rpc()
            .get_skill_effectiveness_feedback(wire::GetSkillEffectivenessFeedbackRequest {
                workspace_id: request.workspace_id,
                stable_skill_name: request.stable_skill_name,
                lifecycle_version_id: request.lifecycle_version_id,
            })
            .await
            .map_err(crate::map_status)?
            .into_inner();
        map_skill_effectiveness_feedback_snapshot(
            reply.snapshot.ok_or_else(|| {
                missing_skill_effectiveness_field("get_skill_effectiveness_feedback.snapshot")
            })?,
            "get_skill_effectiveness_feedback.snapshot",
        )
    }
}
