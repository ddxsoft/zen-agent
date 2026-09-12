use std::path::Path;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use zen_agent_core::DockerSandboxProfileConfig;
use zen_agent_domain::{
    BackendGeneration, MountAccess, PreparedEvidenceRecord, PreparedSandboxEvidence,
    SandboxArtifactIdentity, SandboxAttestation, SandboxErrorCode, SandboxExecutionPlan,
    SandboxLease, SandboxPrepareRequest, SandboxRuntimeError, SecurityDigest,
};

use super::{
    build_docker_create_invocation, verify_docker_prepared_inspect, DockerCommandOutput,
    DockerCreateRecoveryIdentity, DockerInvocation, DockerOutputCandidate, DockerOutputLimits,
    DockerPreparedSpecInput, DockerReconcileObservation, DockerSealedSnapshot,
};

#[async_trait]
pub trait DockerPrepareControl: Send + Sync {
    async fn create(
        &self,
        invocation: DockerInvocation,
    ) -> Result<DockerCommandOutput, SandboxRuntimeError>;

    async fn inspect(&self, container_id: &str)
        -> Result<DockerCommandOutput, SandboxRuntimeError>;

    async fn discover_create(
        &self,
        identity: &DockerCreateRecoveryIdentity,
    ) -> Result<Vec<DockerReconcileObservation>, SandboxRuntimeError>;

    async fn remove(&self, container_id: &str) -> Result<(), SandboxRuntimeError>;

    async fn verify_absent(&self, container_id: &str) -> Result<bool, SandboxRuntimeError>;
}

pub struct DockerPreparedLease {
    lease: SandboxLease,
    record: PreparedEvidenceRecord,
    container_id: String,
    snapshot: Option<DockerSealedSnapshot>,
    spec_input: DockerPreparedSpecInput,
    working_directory: String,
    executable_identity: String,
    wall_clock_ms: u64,
    environment_policy: zen_agent_domain::EnvironmentPolicy,
    max_input_bytes: u64,
    process_session_ttl_seconds: Option<u64>,
    output_limits: DockerOutputLimits,
    pending_output: Option<DockerOutputCandidate>,
}

impl DockerPreparedLease {
    pub fn lease(&self) -> &SandboxLease {
        &self.lease
    }

    pub fn record(&self) -> &PreparedEvidenceRecord {
        &self.record
    }

    pub fn container_id(&self) -> &str {
        &self.container_id
    }

    pub fn snapshot(&self) -> &DockerSealedSnapshot {
        self.snapshot
            .as_ref()
            .expect("non-terminated Docker lease retains its snapshot")
    }

    pub(crate) fn lease_mut(&mut self) -> &mut SandboxLease {
        &mut self.lease
    }

    pub(crate) fn spec_input(&self) -> &DockerPreparedSpecInput {
        &self.spec_input
    }

    pub(crate) fn working_directory(&self) -> &str {
        &self.working_directory
    }

    pub(crate) fn executable_identity(&self) -> &str {
        &self.executable_identity
    }

    pub(crate) const fn wall_clock_ms(&self) -> u64 {
        self.wall_clock_ms
    }

    pub(crate) fn environment_policy(&self) -> &zen_agent_domain::EnvironmentPolicy {
        &self.environment_policy
    }

    pub(crate) const fn max_input_bytes(&self) -> u64 {
        self.max_input_bytes
    }

    pub(crate) const fn process_session_ttl_seconds(&self) -> Option<u64> {
        self.process_session_ttl_seconds
    }

    pub fn into_parts(
        self,
    ) -> (
        SandboxLease,
        PreparedEvidenceRecord,
        String,
        Option<DockerSealedSnapshot>,
    ) {
        (self.lease, self.record, self.container_id, self.snapshot)
    }

    pub(crate) fn discard_snapshot(&mut self) -> Result<(), SandboxRuntimeError> {
        if let Some(snapshot) = self.snapshot.as_ref() {
            snapshot.discard()?;
        }
        self.snapshot = None;
        Ok(())
    }

    pub(crate) fn has_pending_output(&self) -> bool {
        self.pending_output.is_some()
    }

    pub(crate) fn stage_output(&mut self, tar: Vec<u8>) -> Result<(), SandboxRuntimeError> {
        if self.pending_output.is_some() {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::TerminationFailed,
            ));
        }
        let candidate = self.snapshot().stage_output_tar(
            self.lease.prepared_evidence().execution_id(),
            std::io::Cursor::new(tar),
            self.output_limits,
        )?;
        self.pending_output = Some(candidate);
        Ok(())
    }

    pub(crate) fn discard_snapshot_preserving_output(&mut self) -> Result<(), SandboxRuntimeError> {
        if let Some(snapshot) = self.snapshot.as_ref() {
            snapshot.discard_inputs_preserving_output()?;
        }
        self.snapshot = None;
        Ok(())
    }

    pub(crate) fn take_pending_output(&mut self) -> Option<DockerOutputCandidate> {
        self.pending_output.take()
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn prepare_stopped_docker_container<C: DockerPrepareControl>(
    profile: &DockerSandboxProfileConfig,
    docker_config_root: &Path,
    generation: BackendGeneration,
    service_instance: &str,
    plan: &SandboxExecutionPlan,
    attestation: &SandboxAttestation,
    request: SandboxPrepareRequest,
    mut snapshot: DockerSealedSnapshot,
    control: &C,
) -> Result<DockerPreparedLease, SandboxRuntimeError> {
    let pre_create = (|| {
        if generation != attestation.generation() {
            return Err(stale());
        }
        attestation.verify_plan(plan)?;
        snapshot.revalidate()?;
        validate_workspace_projection(plan)?;
        let control_root = exact_control_root(&snapshot)?.to_path_buf();
        let working_directory =
            project_workspace_path(plan, plan.working_directory().display_path())?;
        let authorization_root = std::fs::canonicalize(plan.authorization_root().display_path())
            .map_err(|_| capability_mismatch())?;
        let executable = std::fs::canonicalize(plan.executable().display_path())
            .map_err(|_| capability_mismatch())?;
        let bundle_source = executable.parent().ok_or_else(capability_mismatch)?;
        let bundle_relative = bundle_source
            .strip_prefix(&authorization_root)
            .map_err(|_| capability_mismatch())?;
        let bundle_root = snapshot.root().join(bundle_relative);
        let bundle_manifest =
            zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify_linux_abi(
                &bundle_root,
                &profile.image_identity.platform,
            )
            .map_err(|_| capability_mismatch())?;
        let executable_name = executable
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(capability_mismatch)?;
        if bundle_manifest.entry != executable_name {
            return Err(capability_mismatch());
        }
        let mut executable_paths = vec![bundle_root.join(&bundle_manifest.entry)];
        if let Some(interpreter) = &bundle_manifest.interpreter {
            executable_paths.push(bundle_root.join(&interpreter.path));
        }
        snapshot.publish_container_projection(&executable_paths)?;
        let executable_identity = plan
            .executable()
            .resource_identity()
            .content_digest()
            .ok_or_else(capability_mismatch)?
            .as_str()
            .to_owned();
        let wall_clock_ms = plan.resources().wall_clock_ms();
        let output_limits = DockerOutputLimits::new(
            plan.resources().output_root_bytes(),
            u32::try_from(profile.inode_limits.output).map_err(|_| capability_mismatch())?,
            profile.snapshot_max_entries,
        )?;
        let input = DockerPreparedSpecInput::new(
            plan.execution_id().to_string(),
            request.lease_id().to_string(),
            raw_digest(request.owner_token().as_str().as_bytes())?,
            raw_digest(request.nonce().as_str().as_bytes())?,
            plan.execution_plan_digest().clone(),
            generation.value(),
            service_instance,
            snapshot.root(),
            &bundle_root,
            &control_root,
            plan.process().allow_children,
        )?
        .with_resource_limits(plan.resources().clone())?;
        let recovery_identity = input
            .recovery_identity()
            .map_err(|_| capability_mismatch())?;
        let invocation = build_docker_create_invocation(profile, docker_config_root, &input)
            .map_err(|_| capability_mismatch())?;
        Ok::<_, SandboxRuntimeError>((
            working_directory,
            executable_identity,
            wall_clock_ms,
            output_limits,
            input,
            recovery_identity,
            invocation,
        ))
    })();
    let (
        working_directory,
        executable_identity,
        wall_clock_ms,
        output_limits,
        input,
        recovery_identity,
        invocation,
    ) = match pre_create {
        Ok(value) => value,
        Err(error) => {
            if snapshot.discard().is_err() {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::TerminationFailed,
                ));
            }
            return Err(error);
        }
    };
    let created = match control.create(invocation).await {
        Ok(created) => created,
        Err(error) => {
            recover_failed_create(&recovery_identity, &mut snapshot, control).await?;
            return Err(error);
        }
    };
    if created.exit_code != 0 {
        recover_failed_create(&recovery_identity, &mut snapshot, control).await?;
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::ImageUnavailable,
        ));
    }
    let container_id = match parse_container_id(&created.stdout) {
        Ok(container_id) => container_id,
        Err(error) => {
            recover_failed_create(&recovery_identity, &mut snapshot, control).await?;
            return Err(error);
        }
    };
    let prepared = async {
        let inspected = control.inspect(&container_id).await?;
        if inspected.exit_code != 0 {
            return Err(SandboxRuntimeError::from_code(
                SandboxErrorCode::BackendUnavailable,
            ));
        }
        verify_docker_prepared_inspect(&inspected.stdout, &container_id, profile, &input)?;
        snapshot.revalidate()?;
        let evidence = PreparedSandboxEvidence::new(
            plan,
            attestation,
            request,
            SandboxArtifactIdentity::parse(format!("docker-container:v1:{container_id}"))?,
            Vec::new(),
            snapshot.bindings().to_vec(),
        )?;
        let record = evidence.persistence_record()?;
        Ok::<_, SandboxRuntimeError>((evidence, record))
    }
    .await;
    match prepared {
        Ok((evidence, record)) => Ok(DockerPreparedLease {
            lease: SandboxLease::prepared(evidence),
            record,
            container_id,
            snapshot: Some(snapshot),
            spec_input: input,
            working_directory,
            executable_identity,
            wall_clock_ms,
            environment_policy: plan.environment().clone(),
            max_input_bytes: plan.resources().max_input_bytes(),
            process_session_ttl_seconds: plan.process_session_ttl_seconds(),
            output_limits,
            pending_output: None,
        }),
        Err(error) => {
            recover_failed_create(&recovery_identity, &mut snapshot, control).await?;
            Err(error)
        }
    }
}

async fn recover_failed_create<C: DockerPrepareControl>(
    identity: &DockerCreateRecoveryIdentity,
    snapshot: &mut DockerSealedSnapshot,
    control: &C,
) -> Result<(), SandboxRuntimeError> {
    cleanup_docker_create_artifact(identity, control).await?;
    snapshot.discard().map_err(|_| termination_failed())
}

pub(crate) async fn cleanup_docker_create_artifact<C: DockerPrepareControl>(
    identity: &DockerCreateRecoveryIdentity,
    control: &C,
) -> Result<(), SandboxRuntimeError> {
    let observations = control
        .discover_create(identity)
        .await
        .map_err(|_| termination_failed())?;
    match observations.as_slice() {
        [] => Ok(()),
        [observation] if identity.matches(observation) => {
            control
                .remove(observation.container_id())
                .await
                .map_err(|_| termination_failed())?;
            if !control
                .verify_absent(observation.container_id())
                .await
                .map_err(|_| termination_failed())?
            {
                return Err(termination_failed());
            }
            Ok(())
        }
        _ => Err(termination_failed()),
    }
}

fn termination_failed() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::TerminationFailed)
}

fn project_workspace_path(
    plan: &SandboxExecutionPlan,
    source: &str,
) -> Result<String, SandboxRuntimeError> {
    let authorization_root = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let source = std::fs::canonicalize(source).map_err(|_| capability_mismatch())?;
    let relative = source
        .strip_prefix(authorization_root)
        .map_err(|_| capability_mismatch())?;
    if relative.as_os_str().is_empty() {
        Ok("/workspace".to_owned())
    } else {
        Ok(format!(
            "/workspace/{}",
            relative.to_string_lossy().replace('\\', "/")
        ))
    }
}

fn validate_workspace_projection(plan: &SandboxExecutionPlan) -> Result<(), SandboxRuntimeError> {
    let authorization_root = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let mut exposes_authorization_root = false;
    for mount in plan.mounts() {
        if mount.access() != MountAccess::ReadOnly {
            return Err(capability_mismatch());
        }
        let source = std::fs::canonicalize(mount.source().display_path())
            .map_err(|_| capability_mismatch())?;
        let relative = source
            .strip_prefix(&authorization_root)
            .map_err(|_| capability_mismatch())?;
        let expected = if relative.as_os_str().is_empty() {
            exposes_authorization_root = true;
            "/workspace".to_owned()
        } else {
            format!(
                "/workspace/{}",
                relative.to_string_lossy().replace('\\', "/")
            )
        };
        if mount.target() != expected {
            return Err(capability_mismatch());
        }
    }
    if !exposes_authorization_root {
        return Err(capability_mismatch());
    }
    Ok(())
}

fn exact_control_root(snapshot: &DockerSealedSnapshot) -> Result<&Path, SandboxRuntimeError> {
    let mounts = snapshot.control_mounts();
    if mounts.len() != 3
        || mounts.iter().any(|mount| !mount.read_only())
        || mounts
            .iter()
            .map(|mount| mount.container_path())
            .collect::<std::collections::BTreeSet<_>>()
            != std::collections::BTreeSet::from(["/etc/hosts", "/etc/hostname", "/etc/resolv.conf"])
    {
        return Err(capability_mismatch());
    }
    let root = mounts[0]
        .host_path()
        .parent()
        .ok_or_else(capability_mismatch)?;
    if mounts
        .iter()
        .any(|mount| mount.host_path().parent() != Some(root))
    {
        return Err(capability_mismatch());
    }
    Ok(root)
}

fn parse_container_id(bytes: &[u8]) -> Result<String, SandboxRuntimeError> {
    if bytes.len() > 128 {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ));
    }
    let id = std::str::from_utf8(bytes)
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable))?
        .trim();
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(SandboxRuntimeError::from_code(
            SandboxErrorCode::BackendUnavailable,
        ));
    }
    Ok(id.to_owned())
}

fn raw_digest(bytes: &[u8]) -> Result<SecurityDigest, SandboxRuntimeError> {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes)))
        .map_err(|_| SandboxRuntimeError::from_code(SandboxErrorCode::LeaseStateInvalid))
}

fn stale() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::ExecutionPlanStale)
}

fn capability_mismatch() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::CapabilityMismatch)
}
