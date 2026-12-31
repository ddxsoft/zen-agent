use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use zen_agent_domain::{
    BackendGeneration, BrokeredOutputApplyPlan, BrokeredOutputCandidateEvidence,
    BrokeredOutputMutation, BrokeredOutputPreview, BrokeredOutputPreviewEntry,
    BrokeredOutputStartupReconcileReport, BrokeredOutputStartupReconcileRequest,
    ExecutionAuditState, ExecutionIdentity, ResourceBinding, SandboxArtifactIdentity,
    SandboxErrorCode, SandboxRuntimeError, SecurityDigest, WorkspaceOutputApplyResult,
    WorkspaceOutputApplyRuntimeRequest,
};
use zen_agent_ports::WorkspaceOutputApplyPort;

use crate::sandbox::docker::{DockerOutputCandidate, DockerServiceRootPolicy, DockerSnapshotStore};

#[cfg(test)]
mod tests;
// openat2, renameat2 and statx mount identities belong to the Linux broker.
#[cfg(target_os = "linux")]
mod unix;
#[cfg(any(test, not(any(target_os = "linux", windows))))]
mod unsupported;
#[cfg(windows)]
mod windows;

pub struct FilesystemWorkspaceOutputBroker {
    service_root: PathBuf,
    service_root_policy: DockerServiceRootPolicy,
    service_root_authority_digest: SecurityDigest,
    generation: BackendGeneration,
    workspace_guards: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl FilesystemWorkspaceOutputBroker {
    pub fn from_docker_service_root_policy(
        service_root_policy: DockerServiceRootPolicy,
        generation: BackendGeneration,
    ) -> Result<Self, SandboxRuntimeError> {
        let service_root = platform::canonical_plain_directory(&service_root_policy.root)?;
        let authority = DockerSnapshotStore::new(service_root_policy.clone(), 4096)?;
        let service_root_authority_digest = authority.authority_digest().clone();
        Ok(Self {
            service_root,
            service_root_policy,
            service_root_authority_digest,
            generation,
            workspace_guards: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn service_root_authority_digest(&self) -> &SecurityDigest {
        &self.service_root_authority_digest
    }

    pub fn capture_workspace_root(
        &self,
        workspace_root: &Path,
    ) -> Result<ResourceBinding, SandboxRuntimeError> {
        platform::capture_directory_binding(workspace_root)
    }

    pub fn capture_workspace_file(
        &self,
        workspace_root: &Path,
        relative_path: &str,
        max_bytes: u64,
    ) -> Result<ResourceBinding, SandboxRuntimeError> {
        platform::capture_file_binding(workspace_root, relative_path, max_bytes)
    }

    pub fn capture_candidate(
        &self,
        execution_id: &ExecutionIdentity,
        max_entries: u64,
        max_total_bytes: u64,
    ) -> Result<BrokeredOutputCandidateEvidence, SandboxRuntimeError> {
        let root = self.candidate_root(execution_id);
        platform::verify_descendant_directory(&self.service_root, &root)?;
        let (candidate_digest, bytes, entries) =
            crate::sandbox::docker::snapshot::digest_tree(&root, max_entries)?;
        if bytes > max_total_bytes || entries > max_entries {
            return Err(error(SandboxErrorCode::OutputLimitExceeded));
        }
        BrokeredOutputCandidateEvidence::new(
            execution_id.clone(),
            candidate_digest,
            SandboxArtifactIdentity::parse(format!("docker-output-v1:{execution_id}"))?,
            self.service_root_authority_digest.clone(),
            self.generation,
            max_entries,
            max_total_bytes,
        )
        .map_err(|_| error(SandboxErrorCode::ResourceIdentityChanged))
    }

    pub fn capture_staged_candidate(
        &self,
        candidate: &DockerOutputCandidate,
    ) -> Result<BrokeredOutputCandidateEvidence, SandboxRuntimeError> {
        candidate.revalidate()?;
        let expected_root = self.candidate_root(candidate.source_execution_id());
        if candidate.root() != expected_root
            || candidate.max_entries() == 0
            || candidate.max_total_bytes() == 0
        {
            return Err(changed());
        }
        let evidence = self.capture_candidate(
            candidate.source_execution_id(),
            candidate.max_entries(),
            candidate.max_total_bytes(),
        )?;
        if evidence.candidate_digest() != candidate.digest() {
            return Err(changed());
        }
        Ok(evidence)
    }

    pub async fn prepare_apply_plan(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        workspace_id: &str,
        workspace_root: &Path,
    ) -> Result<BrokeredOutputApplyPlan, SandboxRuntimeError> {
        let preview = <Self as WorkspaceOutputApplyPort>::preview(self, candidate).await?;
        let workspace_binding = self.capture_workspace_root(workspace_root)?;
        let mut mutations = Vec::with_capacity(preview.entries().len());
        for entry in preview.entries() {
            let relative_path = entry.relative_path().to_owned();
            let source_limit = entry.bytes().max(1);
            match std::fs::symlink_metadata(workspace_root.join(&relative_path)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    mutations.push(BrokeredOutputMutation::Create {
                        relative_path,
                        source_digest: entry.source_digest().clone(),
                        max_bytes: source_limit,
                    });
                }
                Ok(metadata) => {
                    // The approved ceiling bounds the preimage. The replacement
                    // can be smaller than the file already in the workspace.
                    // Reserve this file's bounded preimage, not the entire bundle
                    // ceiling for every replacement in a multi-file plan.
                    let preimage_limit = metadata.len().max(source_limit);
                    if preimage_limit > candidate.max_total_bytes() {
                        return Err(changed());
                    }
                    let expected_target = self.capture_workspace_file(
                        workspace_root,
                        &relative_path,
                        preimage_limit,
                    )?;
                    let expected_target_digest = expected_target
                        .resource_identity()
                        .content_digest()
                        .cloned()
                        .ok_or_else(changed)?;
                    mutations.push(BrokeredOutputMutation::Replace {
                        relative_path,
                        source_digest: entry.source_digest().clone(),
                        expected_target,
                        expected_target_digest,
                        max_bytes: preimage_limit,
                    });
                }
                Err(_) => return Err(changed()),
            }
        }
        BrokeredOutputApplyPlan::new(zen_agent_domain::BrokeredOutputApplyPlanInput {
            source_execution_id: candidate.source_execution_id().clone(),
            candidate_digest: candidate.candidate_digest().clone(),
            candidate_evidence_digest: candidate.evidence_digest().clone(),
            workspace_id: workspace_id.to_owned(),
            workspace_root: workspace_binding,
            mutations,
            max_files: candidate.max_entries(),
            max_total_bytes: candidate.max_total_bytes(),
        })
        .map_err(|_| changed())
    }

    pub async fn apply_once(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        plan: &BrokeredOutputApplyPlan,
    ) -> Result<WorkspaceOutputApplyResult, SandboxRuntimeError> {
        let guard = {
            let mut guards = self.workspace_guards.lock().map_err(|_| unavailable())?;
            guards
                .entry(plan.workspace_id().to_owned())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let _permit = guard.lock().await;
        self.apply_validated_once(candidate, plan)
    }

    fn apply_validated_once(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        plan: &BrokeredOutputApplyPlan,
    ) -> Result<WorkspaceOutputApplyResult, SandboxRuntimeError> {
        if candidate.service_root_authority_digest() != &self.service_root_authority_digest
            || candidate.backend_generation() != self.generation
            || plan.source_execution_id() != candidate.source_execution_id()
            || plan.candidate_digest() != candidate.candidate_digest()
            || plan.candidate_evidence_digest() != candidate.evidence_digest()
            || plan.mutations().len() as u64 > candidate.max_entries()
            || plan.max_total_bytes() > candidate.max_total_bytes()
        {
            return Err(diagnostic_changed("candidate and plan binding mismatch"));
        }
        let observed_authority = DockerSnapshotStore::new(self.service_root_policy.clone(), 4096)?;
        if observed_authority.authority_digest() != &self.service_root_authority_digest {
            return Err(diagnostic_changed("service root authority changed"));
        }
        let candidate_root = self.candidate_root(candidate.source_execution_id());
        platform::verify_descendant_directory(&self.service_root, &candidate_root)?;
        let (observed_digest, bytes, entries) = crate::sandbox::docker::snapshot::digest_tree(
            &candidate_root,
            candidate.max_entries(),
        )?;
        if &observed_digest != candidate.candidate_digest()
            || bytes > candidate.max_total_bytes()
            || entries > candidate.max_entries()
        {
            return Err(diagnostic_changed("candidate evidence changed"));
        }
        let workspace = PathBuf::from(plan.workspace_root().display_path());
        if platform::capture_directory_binding(&workspace)? != *plan.workspace_root() {
            return Err(diagnostic_changed("workspace root identity changed"));
        }
        let mut applied = Vec::with_capacity(plan.mutations().len());
        for mutation in plan.mutations() {
            let mutation_result = match mutation {
                BrokeredOutputMutation::Create {
                    relative_path,
                    source_digest,
                    max_bytes,
                } => platform::create_no_replace(
                    &candidate_root,
                    &workspace,
                    relative_path,
                    source_digest,
                    *max_bytes,
                ),
                BrokeredOutputMutation::Replace {
                    relative_path,
                    source_digest,
                    expected_target,
                    expected_target_digest,
                    max_bytes,
                } => platform::replace_exact(
                    &candidate_root,
                    &workspace,
                    relative_path,
                    source_digest,
                    expected_target,
                    expected_target_digest,
                    *max_bytes,
                ),
            };
            if let Err(failure) = mutation_result {
                return Err(if applied.is_empty() {
                    failure
                } else {
                    error(SandboxErrorCode::OutputApplyAmbiguous)
                });
            }
            applied.push(mutation.relative_path().to_owned());
        }
        platform::discard_candidate(&self.service_root, &candidate_root)
            .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
        WorkspaceOutputApplyResult::new(applied)
            .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))
    }

    fn candidate_root(&self, execution_id: &ExecutionIdentity) -> PathBuf {
        self.service_root
            .join("sandbox")
            .join("docker")
            .join(execution_id.to_string())
            .join("output.staging")
    }

    pub(crate) async fn read_document_files(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<BTreeMap<String, Vec<u8>>, SandboxRuntimeError> {
        if candidate.max_entries() > 4096
            || candidate.max_total_bytes()
                > zen_agent_domain::document_delivery::DOCUMENT_BUNDLE_MAX
        {
            return Err(changed());
        }
        let preview = self.preview(candidate).await?;
        if preview.entries().len() > 22 {
            return Err(changed());
        }
        let root = self.candidate_root(candidate.source_execution_id());
        let mut files = BTreeMap::new();
        let mut total = 0u64;
        for entry in preview.entries() {
            let name = entry.relative_path();
            let limit = match name {
                "manifest.json" => 65536,
                "report.pdf" => 8 * 1024 * 1024,
                _ if (1..=20).any(|page| name == format!("page-{page:03}.png")) => 1024 * 1024,
                _ => return Err(changed()),
            };
            if entry.bytes() == 0 || entry.bytes() > limit {
                return Err(changed());
            }
            let bytes = platform::read_candidate_file(&self.service_root, &root, name, limit)?;
            total = total.checked_add(bytes.len() as u64).ok_or_else(changed)?;
            if bytes.len() as u64 != entry.bytes()
                || SecurityDigest::parse(format!(
                    "sha256:{}",
                    zen_agent_domain::document_delivery::document_sha256(&bytes)
                ))
                .map_err(|_| changed())?
                    != *entry.source_digest()
                || total > candidate.max_total_bytes()
            {
                return Err(changed());
            }
            files.insert(name.to_owned(), bytes);
        }
        if self.capture_candidate(
            candidate.source_execution_id(),
            candidate.max_entries(),
            candidate.max_total_bytes(),
        )? != *candidate
        {
            return Err(changed());
        }
        Ok(files)
    }
}

#[async_trait]
impl WorkspaceOutputApplyPort for FilesystemWorkspaceOutputBroker {
    async fn preview(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<BrokeredOutputPreview, SandboxRuntimeError> {
        let observed = self.capture_candidate(
            candidate.source_execution_id(),
            candidate.max_entries(),
            candidate.max_total_bytes(),
        )?;
        if &observed != candidate {
            return Err(changed());
        }
        let root = self.candidate_root(candidate.source_execution_id());
        let entries =
            crate::sandbox::docker::snapshot::preview_tree_files(&root, candidate.max_entries())?
                .into_iter()
                .map(|(relative_path, digest, bytes)| {
                    BrokeredOutputPreviewEntry::new(relative_path, digest, bytes)
                        .map_err(|_| changed())
                })
                .collect::<Result<Vec<_>, _>>()?;
        BrokeredOutputPreview::new(candidate, entries).map_err(|_| changed())
    }

    async fn prepare_apply_plan(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        workspace_id: &str,
        workspace_root: &Path,
    ) -> Result<BrokeredOutputApplyPlan, SandboxRuntimeError> {
        FilesystemWorkspaceOutputBroker::prepare_apply_plan(
            self,
            candidate,
            workspace_id,
            workspace_root,
        )
        .await
    }

    async fn apply_once(
        &self,
        request: WorkspaceOutputApplyRuntimeRequest,
    ) -> Result<WorkspaceOutputApplyResult, SandboxRuntimeError> {
        FilesystemWorkspaceOutputBroker::apply_once(self, request.candidate(), request.plan()).await
    }

    async fn discard(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<(), SandboxRuntimeError> {
        if candidate.service_root_authority_digest() != &self.service_root_authority_digest
            || candidate.backend_generation() != self.generation
        {
            return Err(changed());
        }
        let root = self.candidate_root(candidate.source_execution_id());
        let service_root =
            std::fs::symlink_metadata(&self.service_root).map_err(|_| unavailable())?;
        if !service_root.file_type().is_dir() {
            return Err(unavailable());
        }
        match std::fs::symlink_metadata(root.parent().ok_or_else(unavailable)?) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(unavailable()),
            Ok(_) => {}
        }
        platform::discard_candidate(&self.service_root, &root)
    }

    async fn reconcile_startup(
        &self,
        request: BrokeredOutputStartupReconcileRequest,
    ) -> Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError> {
        let mut preserved = std::collections::BTreeSet::new();
        for entry in request.candidates().iter().filter(|entry| {
            matches!(
                entry.state(),
                ExecutionAuditState::Starting | ExecutionAuditState::Running
            )
        }) {
            let candidate = entry.candidate().ok_or_else(changed)?;
            if candidate.service_root_authority_digest() != &self.service_root_authority_digest
                || candidate.backend_generation() != self.generation
            {
                return Err(changed());
            }
            preserved.insert(candidate.source_execution_id().to_string());
        }
        for candidate in request.pending_approvals() {
            self.preview(candidate).await?;
            if !preserved.insert(candidate.source_execution_id().to_string()) {
                return Err(changed());
            }
        }
        let mut discarded = 0_u64;
        let mut ambiguous = 0_u64;
        let mut disposed_unclaimed = 0_u64;
        for entry in request.candidates() {
            match entry.state() {
                ExecutionAuditState::Intent | ExecutionAuditState::Prepared => {
                    if let Some(candidate) = entry.candidate() {
                        self.discard(candidate).await?;
                        discarded += 1;
                    }
                }
                ExecutionAuditState::Starting | ExecutionAuditState::Running => ambiguous += 1,
                _ => return Err(changed()),
            }
        }
        let docker_root = self.service_root.join("sandbox").join("docker");
        if request.sweep_unclaimed() && docker_root.exists() {
            for entry in std::fs::read_dir(&docker_root).map_err(|_| unavailable())? {
                let entry = entry.map_err(|_| unavailable())?;
                let name = entry.file_name().to_string_lossy().to_string();
                if zen_agent_domain::ExecutionIdentity::parse(&name).is_err()
                    || preserved.contains(&name)
                {
                    continue;
                }
                let candidate_root = entry.path().join("output.staging");
                if candidate_root.exists() {
                    platform::discard_candidate(&self.service_root, &candidate_root)?;
                    disposed_unclaimed += 1;
                }
            }
        }
        BrokeredOutputStartupReconcileReport::new(
            request.candidates().len() as u64,
            discarded,
            ambiguous,
            disposed_unclaimed,
        )
        .map_err(|_| changed())
    }
}

fn error(code: SandboxErrorCode) -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(code)
}

fn diagnostic_changed(detail: &'static str) -> SandboxRuntimeError {
    SandboxRuntimeError::new(SandboxErrorCode::ResourceIdentityChanged, detail)
        .unwrap_or_else(|error| error)
}

fn unavailable() -> SandboxRuntimeError {
    error(SandboxErrorCode::BackendUnavailable)
}

fn changed() -> SandboxRuntimeError {
    error(SandboxErrorCode::ResourceIdentityChanged)
}

#[cfg(target_os = "linux")]
use unix as platform;
#[cfg(not(any(target_os = "linux", windows)))]
use unsupported as platform;
#[cfg(windows)]
use windows as platform;
