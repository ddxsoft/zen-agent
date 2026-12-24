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
    output_requested: bool,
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

    pub(crate) const fn output_requested(&self) -> bool {
        self.output_requested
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
        let is_mcp_write = is_mcp_write_plan(plan);
        let repository_projection = if plan.process().operation
            == zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery
        {
            let repository = readonly_git_repository(plan)?;
            Some(
                snapshot.root().join(
                    repository
                        .strip_prefix(&authorization_root)
                        .map_err(|_| capability_mismatch())?,
                ),
            )
        } else {
            None
        };
        let executable = std::fs::canonicalize(plan.executable().display_path())
            .map_err(|_| capability_mismatch())?;
        let bundle_source = executable.parent().ok_or_else(capability_mismatch)?;
        let bundle_root = if is_mcp_write {
            snapshot.root().to_path_buf()
        } else {
            let bundle_relative = bundle_source
                .strip_prefix(&authorization_root)
                .map_err(|_| capability_mismatch())?;
            snapshot.root().join(bundle_relative)
        };
        let bundle_manifest =
            zen_agent_sandbox_protocol::WorkloadBundleManifest::load_and_verify_linux_abi(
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
            if plan.process().operation == zen_agent_domain::ProcessOperationKind::DocumentRender {
                22
            } else {
                u32::try_from(profile.inode_limits.output).map_err(|_| capability_mismatch())?
            },
            if plan.process().operation == zen_agent_domain::ProcessOperationKind::DocumentRender {
                22
            } else {
                profile.snapshot_max_entries
            },
        )?;
        let output_requested = plan
            .mounts()
            .iter()
            .any(|mount| mount.target() == "/output" && mount.access() == MountAccess::ReadWrite);
        let mut input = DockerPreparedSpecInput::new(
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
        if let Some(repository) = repository_projection {
            input = input.with_readonly_git_repository(&repository)?;
        }
        if plan.process().operation == zen_agent_domain::ProcessOperationKind::DocumentRender {
            input = input.with_document_input(&snapshot.root().join("input"))?;
        }
        if output_requested {
            input = input.with_output_bind(snapshot.prepare_output_bind()?)?;
        }
        if is_mcp_write {
            let mount = plan
                .mounts()
                .iter()
                .find(|mount| {
                    mount.access() == MountAccess::ReadWrite
                        && mount.target().starts_with("/workspace/")
                })
                .ok_or_else(capability_mismatch)?;
            input = input
                .with_mcp_write_mount(Path::new(mount.source().display_path()), mount.target())?;
        }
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
            output_requested,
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
        output_requested,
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
            output_requested,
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
    if plan.process().operation == zen_agent_domain::ProcessOperationKind::DocumentRender {
        let input = document_input_directory(plan)?;
        if std::fs::canonicalize(source).map_err(|_| capability_mismatch())? != input {
            return Err(capability_mismatch());
        }
        return Ok("/input".into());
    }
    if plan.process().operation == zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery {
        let repository = readonly_git_repository(plan)?;
        if std::fs::canonicalize(source).map_err(|_| capability_mismatch())? != repository {
            return Err(capability_mismatch());
        }
        return Ok("/workspace".into());
    }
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

fn is_mcp_write_plan(plan: &SandboxExecutionPlan) -> bool {
    plan.process().operation == zen_agent_domain::ProcessOperationKind::McpStdioServer
        && plan
            .risk()
            .classes()
            .contains(&zen_agent_domain::RiskClass::WorkspaceWrite)
}

fn validate_workspace_projection(plan: &SandboxExecutionPlan) -> Result<(), SandboxRuntimeError> {
    if is_mcp_write_plan(plan) {
        return validate_mcp_write_projection(plan);
    }
    if plan.process().operation == zen_agent_domain::ProcessOperationKind::DocumentRender {
        return document_input_directory(plan).map(|_| ());
    }
    if plan.process().operation == zen_agent_domain::ProcessOperationKind::ReadonlyGitQuery {
        return readonly_git_repository(plan).map(|_| ());
    }
    let authorization_root = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let mut exposes_authorization_root = false;
    for mount in plan.mounts() {
        let source = std::fs::canonicalize(mount.source().display_path())
            .map_err(|_| capability_mismatch())?;
        let relative = source
            .strip_prefix(&authorization_root)
            .map_err(|_| capability_mismatch())?;
        if mount.access() == MountAccess::ReadWrite {
            let bounded_runtime_root = matches!(mount.target(), "/scratch" | "/output")
                && mount.max_bytes().is_some()
                && mount.max_files().is_some();
            if !bounded_runtime_root {
                return Err(capability_mismatch());
            }
            // These are policy bindings for the adapter-owned tmpfs roots
            // created by `build_docker_create_invocation`; they are never host
            // bind mounts and must remain beneath the sealed source snapshot.
            continue;
        }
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

fn validate_mcp_write_projection(plan: &SandboxExecutionPlan) -> Result<(), SandboxRuntimeError> {
    use zen_agent_domain::{ExecutionMode, NetworkMode, ProcessOperationKind, RiskClass};
    if plan.process().operation != ProcessOperationKind::McpStdioServer
        || plan.process().mode != ExecutionMode::ProcessSession
        || !plan.process().allow_children
        || !plan.process().kill_process_tree
        || !plan.risk().classes().contains(&RiskClass::WorkspaceWrite)
        || plan.network() != NetworkMode::None
        || plan.mounts().len() != 1
    {
        return Err(capability_mismatch());
    }
    let mount = &plan.mounts()[0];
    if mount.access() != MountAccess::ReadWrite
        || mount.max_bytes().is_none_or(|value| value == 0)
        || mount.max_files().is_none_or(|value| value == 0)
    {
        return Err(capability_mismatch());
    }
    let root = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let scope = std::fs::canonicalize(mount.source().display_path())
        .map_err(|_| capability_mismatch())?;
    if scope == root || !scope.starts_with(&root) {
        return Err(capability_mismatch());
    }
    let relative = scope
        .strip_prefix(&root)
        .map_err(|_| capability_mismatch())?
        .to_string_lossy()
        .replace('\\', "/");
    let normalized =
        zen_agent_domain::normalize_mcp_mutation_scope(&relative).map_err(|_| capability_mismatch())?;
    if normalized != relative || mount.target() != format!("/workspace/{normalized}") {
        return Err(capability_mismatch());
    }
    let working = std::fs::canonicalize(plan.working_directory().display_path())
        .map_err(|_| capability_mismatch())?;
    if working != scope || plan.working_directory() != mount.source() {
        return Err(capability_mismatch());
    }
    let executable = std::fs::canonicalize(plan.executable().display_path())
        .map_err(|_| capability_mismatch())?;
    let bundle = executable.parent().ok_or_else(capability_mismatch)?;
    if !bundle.starts_with(&root)
        || !executable.starts_with(&root)
        || executable == scope
        || executable.starts_with(&scope)
        || bundle == scope
        || bundle.starts_with(&scope)
        || scope.starts_with(&bundle)
    {
        return Err(capability_mismatch());
    }
    if plan.inputs().len() > 1 {
        return Err(capability_mismatch());
    }
    if let Some(input) = plan.inputs().first() {
        if std::fs::canonicalize(input.display_path()).map_err(|_| capability_mismatch())?
            != bundle
        {
            return Err(capability_mismatch());
        }
    }
    Ok(())
}

fn document_input_directory(
    plan: &SandboxExecutionPlan,
) -> Result<std::path::PathBuf, SandboxRuntimeError> {
    // SandboxExecutionPlan validates the entire closed once-only document contract.
    let root = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let input = std::fs::canonicalize(plan.working_directory().display_path())
        .map_err(|_| capability_mismatch())?;
    if input != root.join("input") {
        return Err(capability_mismatch());
    }
    let entries = std::fs::read_dir(&input)
        .map_err(|_| capability_mismatch())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| capability_mismatch())?;
    if entries.len() != 1 || entries[0].file_name() != "report.json" {
        return Err(capability_mismatch());
    }
    let metadata =
        std::fs::symlink_metadata(input.join("report.json")).map_err(|_| capability_mismatch())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 65_536 {
        return Err(capability_mismatch());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(capability_mismatch());
        }
    }
    Ok(input)
}

// Only the closed Git one-shot contract may project a repository subtree.
// The sealed authorization tree still owns the bundle and source binding;
// these siblings never become contents of the container's /workspace.
fn readonly_git_repository(
    plan: &SandboxExecutionPlan,
) -> Result<std::path::PathBuf, SandboxRuntimeError> {
    use zen_agent_domain::{
        BackendKind, EnvironmentPolicy, ExecutionMode, NetworkMode, ProcessOperationKind,
    };
    if plan.backend() != BackendKind::Docker
        || plan.process().operation != ProcessOperationKind::ReadonlyGitQuery
        || plan.process().mode != ExecutionMode::OneShot
        || plan.process().allow_children
        || !plan.process().kill_process_tree
        || plan.network() != NetworkMode::None
        || plan.environment() != &EnvironmentPolicy::empty()
        || !matches!(
            plan.tool_name(),
            "native.git.status" | "native.git.log" | "native.git.diff" | "native.git.show"
        )
        || plan.mounts().len() != 1
    {
        return Err(capability_mismatch());
    }
    let mount = &plan.mounts()[0];
    if mount.source() != plan.working_directory()
        || mount.target() != "/workspace"
        || mount.access() != MountAccess::ReadOnly
    {
        return Err(capability_mismatch());
    }
    let authorization = std::fs::canonicalize(plan.authorization_root().display_path())
        .map_err(|_| capability_mismatch())?;
    let repository = std::fs::canonicalize(plan.working_directory().display_path())
        .map_err(|_| capability_mismatch())?;
    let executable = std::fs::canonicalize(plan.executable().display_path())
        .map_err(|_| capability_mismatch())?;
    if repository == authorization
        || !repository.starts_with(&authorization)
        || !executable.starts_with(&authorization)
        || executable.starts_with(&repository)
        || executable.file_name().and_then(|name| name.to_str()) != Some("zen-agent-git-query")
    {
        return Err(capability_mismatch());
    }
    let git =
        std::fs::symlink_metadata(repository.join(".git")).map_err(|_| capability_mismatch())?;
    if !git.is_dir() || git.file_type().is_symlink() {
        return Err(capability_mismatch());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if git.file_attributes() & 0x400 != 0 {
            return Err(capability_mismatch());
        }
    }
    Ok(repository)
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

#[cfg(test)]
pub(super) mod test_support {
    use std::collections::BTreeSet;

    use sha2::{Digest, Sha256};
    use zen_agent_domain::{
        ApprovalMode, ApprovalScope, BackendGeneration, CapabilitySet, EnvironmentPolicy,
        ExecutionIdentity, ExecutionMode, ExecutionOrigin, LeaseNonce, LeaseOwnerToken,
        MountAccess, MountRule, NetworkMode, ProcessOperationKind, ProcessPolicy, ResourceBinding,
        ResourceIdentity, ResourceLimits, RiskAssessment, RiskClass, SandboxArtifactIdentity,
        SandboxAttestation, SandboxControl, SandboxExecRequest, SandboxExecutionPlan,
        SandboxExecutionPlanInput, SandboxLease, SandboxLeaseId, SandboxPrepareRequest,
        SandboxRequestIdentity, SecurityDigest,
    };

    use super::{DockerOutputLimits, DockerPreparedLease, DockerPreparedSpecInput};
    use crate::sandbox::docker::{
        inspect_docker_service_root_policy, DockerCommandOutput, DockerCreateRecoveryIdentity,
        DockerInvocation, DockerPrepareControl, DockerReconcileObservation, DockerSnapshotStore,
    };
    use zen_agent_domain::SandboxRuntimeError;

    pub(in crate::sandbox::docker) struct PreparedFixture {
        pub(in crate::sandbox::docker) _source: tempfile::TempDir,
        pub(in crate::sandbox::docker) _service: tempfile::TempDir,
        pub(in crate::sandbox::docker) prepared: DockerPreparedLease,
        pub(in crate::sandbox::docker) snapshot_root: std::path::PathBuf,
        pub(in crate::sandbox::docker) request: SandboxExecRequest,
        pub(in crate::sandbox::docker) attestation: SandboxAttestation,
    }

    pub(in crate::sandbox::docker) fn running_process_session_fixture() -> PreparedFixture {
        process_session_fixture(true)
    }

    pub(in crate::sandbox::docker) fn prepared_process_session_fixture() -> PreparedFixture {
        process_session_fixture(false)
    }

    fn process_session_fixture(running: bool) -> PreparedFixture {
        let source = tempfile::tempdir().unwrap();
        let service = tempfile::tempdir().unwrap();
        write_bundle(&source.path().join("src"));
        #[cfg(windows)]
        protect_fixture_dacl(service.path());
        let service_policy = inspect_docker_service_root_policy(service.path()).unwrap();
        let attestation = attestation();
        let plan = plan(source.path(), &attestation);
        let store = DockerSnapshotStore::new(service_policy, 32).unwrap();
        let approved = plan
            .approved_resource_bindings()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let snapshot = store
            .seal_plan_bindings_owned(
                plan.execution_id(),
                plan.authorization_root(),
                &approved,
                plan.resources().max_input_bytes(),
                "service-a",
                BackendGeneration::new(7).unwrap(),
            )
            .unwrap();
        let snapshot_root = snapshot.root().to_path_buf();
        let control_root = snapshot.control_mounts()[0]
            .host_path()
            .parent()
            .unwrap()
            .to_path_buf();
        let prepare = SandboxPrepareRequest::new(
            SandboxLeaseId::parse("00000000-0000-4000-8000-000000000002").unwrap(),
            LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
            LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
        );
        let input = DockerPreparedSpecInput::new(
            plan.execution_id().to_string(),
            prepare.lease_id().to_string(),
            digest_bytes(prepare.owner_token().as_str().as_bytes()),
            digest_bytes(prepare.nonce().as_str().as_bytes()),
            plan.execution_plan_digest().clone(),
            7,
            "service-a",
            snapshot.root(),
            &snapshot.root().join("src"),
            &control_root,
            true,
        )
        .unwrap()
        .with_resource_limits(limits())
        .unwrap();
        let evidence = zen_agent_domain::PreparedSandboxEvidence::new(
            &plan,
            &attestation,
            prepare,
            SandboxArtifactIdentity::parse(format!("docker-container:v1:{}", "a".repeat(64)))
                .unwrap(),
            Vec::new(),
            snapshot.bindings().to_vec(),
        )
        .unwrap();
        let record = evidence.persistence_record().unwrap();
        let request =
            SandboxExecRequest::new(vec!["/.zen-bundle/tool".to_owned()], Vec::new(), 65_536)
                .unwrap();
        let mut lease = SandboxLease::prepared(evidence);
        if running {
            lease
                .authorize_activation(ExecutionMode::ProcessSession, &request)
                .unwrap();
            lease.mark_running().unwrap();
        }
        let prepared = DockerPreparedLease {
            lease,
            record,
            container_id: "a".repeat(64),
            snapshot: Some(snapshot),
            spec_input: input,
            working_directory: "/workspace/src".to_owned(),
            executable_identity: digest_bytes(&elf()).as_str().to_owned(),
            wall_clock_ms: 1_000,
            environment_policy: EnvironmentPolicy::empty(),
            max_input_bytes: 1_048_576,
            process_session_ttl_seconds: Some(60),
            output_requested: false,
            output_limits: DockerOutputLimits::new(4 * 1024 * 1024, 1_024, 10_000).unwrap(),
            pending_output: None,
        };
        PreparedFixture {
            _source: source,
            _service: service,
            prepared,
            snapshot_root,
            request,
            attestation,
        }
    }

    fn attestation() -> SandboxAttestation {
        SandboxAttestation::new(
            zen_agent_domain::BackendKind::Docker,
            "docker-27.3.1".to_owned(),
            CapabilitySet::new([
                SandboxControl::ReadOnlyRoot,
                SandboxControl::FilesystemPolicy,
                SandboxControl::NetworkIsolation,
                SandboxControl::EnvironmentAllowlist,
                SandboxControl::SuspendedStart,
                SandboxControl::ProcessTreeContainment,
                SandboxControl::CpuLimit,
                SandboxControl::MemoryLimit,
                SandboxControl::PidsLimit,
                SandboxControl::DiskLimit,
                SandboxControl::WritableLayerLimit,
                SandboxControl::ScratchLimit,
                SandboxControl::WallClockLimit,
                SandboxControl::InputLimit,
                SandboxControl::OutputLimit,
                SandboxControl::ResourceIdentity,
                SandboxControl::NoNewPrivileges,
                SandboxControl::RestrictedIdentity,
                SandboxControl::RunAsNonRoot,
            ]),
            Some(digest('a')),
            BackendGeneration::new(7).unwrap(),
            Vec::new(),
        )
        .unwrap()
    }

    fn plan(root: &std::path::Path, attestation: &SandboxAttestation) -> SandboxExecutionPlan {
        SandboxExecutionPlan::new(plan_input(root, attestation)).unwrap()
    }

    fn plan_input(
        root: &std::path::Path,
        attestation: &SandboxAttestation,
    ) -> SandboxExecutionPlanInput {
        let root_binding = binding(root, directory_digest(root));
        let working = binding(&root.join("src"), directory_digest(&root.join("src")));
        let executable = binding(&root.join("src/tool"), digest_bytes(&elf()));
        SandboxExecutionPlanInput {
            execution_id: ExecutionIdentity::parse("00000000-0000-4000-8000-000000000001").unwrap(),
            schema_revision: 1,
            policy_revision: "policy-v1".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            origin: ExecutionOrigin::LocalInteractive,
            tool_name: "native.shell.run".to_owned(),
            tool_descriptor_digest: digest('1'),
            backend: zen_agent_domain::BackendKind::Docker,
            backend_version: "docker-27.3.1".to_owned(),
            backend_attestation_digest: attestation.attestation_digest().clone(),
            authorization_root: root_binding.clone(),
            working_directory: working,
            executable,
            inputs: Vec::new(),
            request_identity: SandboxRequestIdentity::from_normalized(
                &["/.zen-bundle/tool"],
                digest_bytes(&[]),
                0,
            )
            .unwrap(),
            mounts: vec![MountRule::new(
                root_binding,
                "/workspace",
                MountAccess::ReadOnly,
                None,
                None,
            )
            .unwrap()],
            network: NetworkMode::None,
            environment: EnvironmentPolicy::empty(),
            environment_values: std::collections::BTreeMap::new(),
            resources: limits(),
            process: ProcessPolicy {
                operation: ProcessOperationKind::OpaqueShell,
                mode: ExecutionMode::ProcessSession,
                allow_children: true,
                kill_process_tree: true,
            },
            process_session_ttl_seconds: Some(60),
            normalized_action_digest: digest('2'),
            risk: RiskAssessment::new([RiskClass::ProcessExecute], ["sandbox.process"]).unwrap(),
            approval_mode: ApprovalMode::ApproveOnce,
            legal_approval_scopes: BTreeSet::from([ApprovalScope::Once]),
            required_controls: attestation.supported_controls().clone(),
        }
    }

    #[test]
    fn document_projection_exposes_only_fixed_input_and_never_private_bundle() {
        let root = tempfile::tempdir().unwrap();
        write_bundle(&root.path().join("src"));
        std::fs::create_dir(root.path().join("workload")).unwrap();
        std::fs::write(
            root.path().join("workload/zen-agent-document-worker"),
            elf(),
        )
        .unwrap();
        std::fs::create_dir(root.path().join("input")).unwrap();
        std::fs::write(root.path().join("input/report.json"), b"{}").unwrap();
        let mut input = plan_input(root.path(), &attestation());
        input.origin = ExecutionOrigin::RemoteHttp;
        input.tool_name = "document.export".into();
        input.policy_revision =
            zen_agent_domain::document_delivery::DOCUMENT_EXECUTION_POLICY.into();
        input.resources = zen_agent_domain::document_delivery::document_resource_limits();
        input.process.operation = ProcessOperationKind::DocumentRender;
        input.process.mode = ExecutionMode::OneShot;
        input.process_session_ttl_seconds = None;
        input.working_directory = binding(
            &root.path().join("input"),
            directory_digest(&root.path().join("input")),
        );
        input.executable = binding(
            &root.path().join("workload/zen-agent-document-worker"),
            digest_bytes(&elf()),
        );
        input.inputs = vec![binding(
            &root.path().join("input/report.json"),
            digest_bytes(b"{}"),
        )];
        input.request_identity = SandboxRequestIdentity::from_normalized(
            &["/.zen-bundle/zen-agent-document-worker"],
            digest_bytes(b""),
            0,
        )
        .unwrap();
        input.mounts = vec![
            MountRule::new(
                input.working_directory.clone(),
                "/input",
                MountAccess::ReadOnly,
                None,
                None,
            )
            .unwrap(),
            MountRule::new(
                input.authorization_root.clone(),
                "/output",
                MountAccess::ReadWrite,
                Some(16 * 1024 * 1024),
                Some(22),
            )
            .unwrap(),
        ];
        input.risk = RiskAssessment::new(
            [RiskClass::Read, RiskClass::ProcessExecute],
            ["sandbox.document_render"],
        )
        .unwrap();
        let plan = SandboxExecutionPlan::new(input).unwrap();
        super::validate_workspace_projection(&plan).unwrap();
        assert_eq!(
            super::project_workspace_path(&plan, plan.working_directory().display_path()).unwrap(),
            "/input"
        );
        assert!(super::project_workspace_path(&plan, root.path().to_str().unwrap()).is_err());
        std::fs::write(root.path().join("input/extra"), b"secret").unwrap();
        assert!(super::validate_workspace_projection(&plan).is_err());
    }

    #[test]
    fn readonly_git_projection_mounts_only_the_bound_repository() {
        let root = tempfile::tempdir().unwrap();
        write_bundle(&root.path().join("src"));
        std::fs::write(root.path().join("src/zen-agent-git-query"), elf()).unwrap();
        std::fs::create_dir_all(root.path().join("repository/.git")).unwrap();
        let repository = binding(
            &root.path().join("repository"),
            directory_digest(&root.path().join("repository")),
        );
        let mut input = plan_input(root.path(), &attestation());
        input.tool_name = "native.git.status".into();
        input.working_directory = repository.clone();
        input.executable = binding(
            &root.path().join("src/zen-agent-git-query"),
            digest_bytes(&elf()),
        );
        input.mounts =
            vec![
                MountRule::new(repository, "/workspace", MountAccess::ReadOnly, None, None)
                    .unwrap(),
            ];
        input.process.operation = ProcessOperationKind::ReadonlyGitQuery;
        input.process.mode = ExecutionMode::OneShot;
        input.process.allow_children = false;
        input.process_session_ttl_seconds = None;
        let git = SandboxExecutionPlan::new(input.clone()).unwrap();
        super::validate_workspace_projection(&git).unwrap();
        assert_eq!(
            super::project_workspace_path(&git, git.working_directory().display_path()).unwrap(),
            "/workspace"
        );
        let mut broad = input.clone();
        broad.mounts = vec![MountRule::new(
            broad.authorization_root.clone(),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()];
        assert!(
            super::validate_workspace_projection(&SandboxExecutionPlan::new(broad).unwrap())
                .is_err()
        );
        let mut wrong_program = input.clone();
        wrong_program.executable = binding(&root.path().join("src/tool"), digest_bytes(&elf()));
        assert!(super::validate_workspace_projection(
            &SandboxExecutionPlan::new(wrong_program).unwrap()
        )
        .is_err());
        input.mounts.push(
            MountRule::new(
                input.authorization_root.clone(),
                "/workspace/private",
                MountAccess::ReadOnly,
                None,
                None,
            )
            .unwrap(),
        );
        assert!(
            super::validate_workspace_projection(&SandboxExecutionPlan::new(input).unwrap())
                .is_err()
        );
    }

    #[test]
    fn readonly_git_projection_does_not_enable_nested_shell_mounts() {
        let root = tempfile::tempdir().unwrap();
        write_bundle(&root.path().join("src"));
        let mut input = plan_input(root.path(), &attestation());
        input.mounts = vec![MountRule::new(
            input.working_directory.clone(),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap()];
        let shell = SandboxExecutionPlan::new(input).unwrap();
        assert!(super::validate_workspace_projection(&shell).is_err());
        assert_eq!(
            super::project_workspace_path(&shell, shell.working_directory().display_path())
                .unwrap(),
            "/workspace/src"
        );
    }

    #[test]
    fn readonly_git_projection_spec_keeps_bundle_private_and_rejects_escape() {
        let fixture = prepared_process_session_fixture();
        let repository = fixture.snapshot_root.join("repository");
        std::fs::create_dir_all(repository.join(".git")).unwrap();
        let input = fixture
            .prepared
            .spec_input
            .clone()
            .with_readonly_git_repository(&repository)
            .unwrap();
        assert_eq!(
            input.workspace_root(),
            std::fs::canonicalize(&repository).unwrap()
        );
        assert!(!input.bundle_root().starts_with(input.workspace_root()));
        assert!(fixture
            .prepared
            .spec_input
            .clone()
            .with_readonly_git_repository(&fixture.snapshot_root)
            .is_err());
        assert!(fixture
            .prepared
            .spec_input
            .clone()
            .with_readonly_git_repository(input.bundle_root())
            .is_err());
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(outside.path().join(".git")).unwrap();
        assert!(fixture
            .prepared
            .spec_input
            .clone()
            .with_readonly_git_repository(outside.path())
            .is_err());
    }

    #[tokio::test]
    async fn mcp_write_projection_bundle_only_snapshot_spec_and_inspect_contract() {
        struct MockPrepareControl {
            container_id: String,
            inspect_wire: Vec<u8>,
            create_argv: std::sync::Mutex<Vec<String>>,
        }
        #[async_trait::async_trait]
        impl DockerPrepareControl for MockPrepareControl {
            async fn create(
                &self,
                invocation: DockerInvocation,
            ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
                *self.create_argv.lock().unwrap() = invocation.argv().to_vec();
                Ok(DockerCommandOutput {
                    exit_code: 0,
                    stdout: format!("{}
", self.container_id).into_bytes(),
                    stderr: Vec::new(),
                })
            }
            async fn inspect(
                &self,
                container_id: &str,
            ) -> Result<DockerCommandOutput, SandboxRuntimeError> {
                assert_eq!(container_id, self.container_id);
                Ok(DockerCommandOutput {
                    exit_code: 0,
                    stdout: self.inspect_wire.clone(),
                    stderr: Vec::new(),
                })
            }
            async fn discover_create(
                &self,
                _identity: &DockerCreateRecoveryIdentity,
            ) -> Result<Vec<DockerReconcileObservation>, SandboxRuntimeError> {
                Ok(Vec::new())
            }
            async fn remove(&self, _container_id: &str) -> Result<(), SandboxRuntimeError> {
                Ok(())
            }
            async fn verify_absent(&self, _container_id: &str) -> Result<bool, SandboxRuntimeError> {
                Ok(true)
            }
        }
        let workspace_dir = tempfile::tempdir().unwrap();
        let workspace = std::fs::canonicalize(workspace_dir.path()).unwrap();
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        let bundle = workspace.join("bundle");
        write_bundle(&bundle);
        let scope = workspace.join("docs/out");
        std::fs::create_dir_all(&scope).unwrap();
        std::fs::create_dir_all(workspace.join(".git")).unwrap();
        std::fs::write(workspace.join(".git/secret"), b"do-not-copy").unwrap();
        let scope = std::fs::canonicalize(scope).unwrap();
        let root_binding = binding(&workspace, directory_digest(&workspace));
        let scope_binding = binding(&scope, directory_digest(&scope));
        let bundle_binding = binding(&bundle, directory_digest(&bundle));
        let executable = bundle.join("tool");
        let executable_binding = binding(&executable, digest_bytes(&elf()));
        let mut input = plan_input(&workspace, &attestation());
        input.tool_name = "mcp.writer.__connect".into();
        input.authorization_root = root_binding.clone();
        input.working_directory = scope_binding.clone();
        input.executable = executable_binding;
        input.inputs = vec![bundle_binding.clone()];
        input.request_identity = SandboxRequestIdentity::from_normalized(
            &["/.zen-bundle/tool"],
            digest_bytes(&[]),
            0,
        )
        .unwrap();
        input.mounts = vec![MountRule::new(
            scope_binding.clone(),
            "/workspace/docs/out",
            MountAccess::ReadWrite,
            Some(1_048_576),
            Some(1_024),
        )
        .unwrap()];
        input.process.operation = ProcessOperationKind::McpStdioServer;
        input.process.mode = ExecutionMode::ProcessSession;
        input.process.allow_children = true;
        input.process_session_ttl_seconds = Some(300);
        input.risk = RiskAssessment::new(
            [RiskClass::WorkspaceWrite, RiskClass::ProcessExecute],
            ["mcp.stdio.write_connect"],
        )
        .unwrap();
        let plan = SandboxExecutionPlan::new(input.clone()).unwrap();
        super::validate_workspace_projection(&plan).unwrap();
        assert_eq!(
            super::project_workspace_path(&plan, plan.working_directory().display_path()).unwrap(),
            "/workspace/docs/out"
        );

        let mut non_mcp = input.clone();
        non_mcp.process.operation = ProcessOperationKind::OpaqueShell;
        non_mcp.tool_name = "native.shell.run".into();
        assert!(super::validate_workspace_projection(
            &SandboxExecutionPlan::new(non_mcp).unwrap()
        )
        .is_err());
        let mut root_mount = input.clone();
        root_mount.mounts[0] = MountRule::new(
            scope_binding.clone(),
            "/workspace",
            MountAccess::ReadWrite,
            Some(1_048_576),
            Some(1_024),
        )
        .unwrap();
        assert!(super::validate_workspace_projection(
            &SandboxExecutionPlan::new(root_mount).unwrap()
        )
        .is_err());
        let git = workspace.join(".git");
        let git = std::fs::canonicalize(git).unwrap();
        let mut sensitive = input.clone();
        sensitive.working_directory = binding(&git, directory_digest(&git));
        sensitive.mounts[0] = MountRule::new(
            sensitive.working_directory.clone(),
            "/workspace/.git",
            MountAccess::ReadWrite,
            Some(1_048_576),
            Some(1_024),
        )
        .unwrap();
        assert!(super::validate_workspace_projection(
            &SandboxExecutionPlan::new(sensitive).unwrap()
        )
        .is_err());

        let service = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        protect_fixture_dacl(service.path());
        let policy = inspect_docker_service_root_policy(service.path()).unwrap();
        let store = DockerSnapshotStore::new(policy, 32).unwrap();
        let approved = plan
            .approved_resource_bindings()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let snapshot = store
            .seal_mcp_write_bundle_owned(
                plan.execution_id(),
                Some(&bundle_binding),
                &bundle,
                &approved,
                plan.resources().max_input_bytes(),
                "service-a",
                BackendGeneration::new(7).unwrap(),
            )
            .unwrap();
        assert!(snapshot.root().join("tool").is_file());
        assert!(!snapshot.root().join("docs").exists());
        assert!(!snapshot.root().join(".git").exists());
        assert_eq!(snapshot.bindings().len(), approved.len());
        for prepared in snapshot.bindings() {
            let approved_path = std::fs::canonicalize(prepared.approved().display_path()).unwrap();
            if approved_path.starts_with(&bundle) {
                assert!(prepared
                    .handle_token()
                    .starts_with("docker-snapshot:v1:"));
            } else {
                assert!(prepared
                    .handle_token()
                    .starts_with("docker-live-bind:v1:"));
            }
        }
        let request = SandboxPrepareRequest::new(
            SandboxLeaseId::parse("00000000-0000-4000-8000-000000000002").unwrap(),
            LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
            LeaseOwnerToken::parse("fedcba9876543210fedcba9876543210").unwrap(),
        );
        zen_agent_domain::PreparedSandboxEvidence::new(
            &plan,
            &attestation(),
            request.clone(),
            SandboxArtifactIdentity::parse(format!("docker-container:v1:{}", "a".repeat(64)))
                .unwrap(),
            Vec::new(),
            snapshot.bindings().to_vec(),
        )
        .unwrap();

        let control_root = snapshot.control_mounts()[0]
            .host_path()
            .parent()
            .unwrap()
            .to_path_buf();
        let profile = crate::sandbox::docker::spec::test_docker_profile();
        let config_root = service.path().join("docker-control-config");
        let lease_id = "00000000-0000-4000-8000-000000000002";
        let spec_input = DockerPreparedSpecInput::new(
            plan.execution_id().to_string(),
            lease_id.to_owned(),
            digest_bytes(request.owner_token().as_str().as_bytes()),
            digest_bytes(request.nonce().as_str().as_bytes()),
            plan.execution_plan_digest().clone(),
            7,
            "service-a",
            snapshot.root(),
            snapshot.root(),
            &control_root,
            plan.process().allow_children,
        )
        .unwrap()
        .with_resource_limits(plan.resources().clone())
        .unwrap()
        .with_mcp_write_mount(&scope, "/workspace/docs/out")
        .unwrap();
        assert!(spec_input
            .clone()
            .with_mcp_write_mount(&scope, "/workspace")
            .is_err());
        assert!(spec_input
            .clone()
            .with_mcp_write_mount(&scope, "/workspace/.git")
            .is_err());
        let invocation =
            super::build_docker_create_invocation(&profile, &config_root, &spec_input).unwrap();
        let argv = invocation.argv();
        let write_mount = argv
            .iter()
            .find(|arg| arg.contains("target=/workspace/docs/out"))
            .expect("writable mutation scope mount");
        assert!(!write_mount.contains("readonly"));
        assert!(!argv
            .iter()
            .any(|arg| arg == "--mount=type=bind,source=/workspace,target=/workspace,readonly"
                || arg.contains("target=/workspace,readonly")
                || arg.ends_with("target=/workspace")));
        assert!(argv.iter().any(|arg| arg == "--network=none"));
        assert!(argv.iter().any(|arg| {
            arg.contains("target=/.zen-bundle") && arg.contains("readonly")
        }));

        let limits = plan.resources();
        let tmpfs = serde_json::json!({
            "/tmp": format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.tmpfs_bytes(),
                profile.inode_limits.tmpfs
            ),
            "/scratch": format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.scratch_bytes(),
                profile.inode_limits.scratch
            ),
            "/output": format!(
                "rw,noexec,nosuid,nodev,size={},nr_inodes={}",
                limits.output_root_bytes(),
                profile.inode_limits.output
            ),
        });
        let bind_source = crate::sandbox::docker::spec::docker_bind_source;
        let mounts = serde_json::json!([
            {
                "Type": "bind",
                "Source": bind_source(snapshot.root()).unwrap(),
                "Destination": "/.zen-bundle",
                "RW": false
            },
            {
                "Type": "bind",
                "Source": bind_source(&control_root.join("hosts")).unwrap(),
                "Destination": "/etc/hosts",
                "RW": false
            },
            {
                "Type": "bind",
                "Source": bind_source(&control_root.join("hostname")).unwrap(),
                "Destination": "/etc/hostname",
                "RW": false
            },
            {
                "Type": "bind",
                "Source": bind_source(&control_root.join("resolv.conf")).unwrap(),
                "Destination": "/etc/resolv.conf",
                "RW": false
            },
            {
                "Type": "bind",
                "Source": bind_source(&scope).unwrap(),
                "Destination": "/workspace/docs/out",
                "RW": true
            }
        ]);
        let container_id = "e".repeat(64);
        let wire = serde_json::json!({
            "Id": container_id,
            "State": {"Running": false},
            "Image": profile.image_identity.config_digest,
            "Path": crate::sandbox::docker::spec::INIT_PATH,
            "Args": ["--protocol", "v1"],
            "Config": {
                "User": format!("{}:{}", profile.container_identity.uid, profile.container_identity.gid),
                "Env": ["PATH="],
                "Entrypoint": [crate::sandbox::docker::spec::INIT_PATH],
                "Healthcheck": null,
                "Volumes": null,
                "Labels": spec_input.labels()
            },
            "HostConfig": {
                "ReadonlyRootfs": true,
                "NetworkMode": "none",
                "IpcMode": "none",
                "PidsLimit": spec_input.container_pids_limit(limits) as i64,
                "Memory": limits.memory_bytes() as i64,
                "MemorySwap": limits.memory_bytes() as i64,
                "NanoCpus": i64::from(limits.cpu_millis()) * 1_000_000,
                "CapDrop": ["ALL"],
                "SecurityOpt": ["no-new-privileges"],
                "Tmpfs": tmpfs
            },
            "Mounts": mounts
        });
        let inspect_wire = serde_json::to_vec(&wire).unwrap();
        super::super::verify_docker_prepared_inspect(
            &inspect_wire,
            &container_id,
            &profile,
            &spec_input,
        )
        .unwrap();
        let mut wrong = wire.clone();
        wrong["Mounts"][4]["Destination"] = serde_json::json!("/workspace");
        assert!(super::super::verify_docker_prepared_inspect(
            &serde_json::to_vec(&wrong).unwrap(),
            &container_id,
            &profile,
            &spec_input
        )
        .is_err());
        let mut read_only = wire;
        read_only["Mounts"][4]["RW"] = serde_json::json!(false);
        assert!(super::super::verify_docker_prepared_inspect(
            &serde_json::to_vec(&read_only).unwrap(),
            &container_id,
            &profile,
            &spec_input
        )
        .is_err());

        let mock = MockPrepareControl {
            container_id: container_id.clone(),
            inspect_wire,
            create_argv: std::sync::Mutex::new(Vec::new()),
        };
        let prepared = super::prepare_stopped_docker_container(
            &profile,
            &config_root,
            BackendGeneration::new(7).unwrap(),
            "service-a",
            &plan,
            &attestation(),
            request,
            snapshot,
            &mock,
        )
        .await
        .unwrap();
        assert_eq!(prepared.container_id(), container_id);
        let created_argv = mock.create_argv.lock().unwrap().clone();
        assert!(created_argv.iter().any(|arg| arg.contains("target=/workspace/docs/out") && !arg.contains("readonly")));
        assert!(!created_argv.iter().any(|arg| arg.ends_with("target=/workspace")));
        assert!(created_argv.iter().any(|arg| arg == "--network=none"));
        prepared.into_parts();
    }

    fn limits() -> ResourceLimits {
        ResourceLimits::new(
            1_000,
            512 * 1024 * 1024,
            32,
            64 * 1024 * 1024,
            64 * 1024 * 1024,
            8 * 1024 * 1024,
            4 * 1024 * 1024,
            120_000,
            1_048_576,
            65_536,
        )
        .unwrap()
    }

    fn write_bundle(root: &std::path::Path) {
        std::fs::create_dir_all(root).unwrap();
        let executable = elf();
        std::fs::write(root.join("tool"), &executable).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "schema_revision": "v0.20.0-workload-bundle-v1",
                "platform": "linux",
                "entry": "tool",
                "entry_sha256": digest_bytes(&executable).as_str(),
                "interpreter": null,
                "dependencies": []
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn elf() -> Vec<u8> {
        let mut bytes = vec![0_u8; 120];
        let size = bytes.len() as u64;
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
        bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
        bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
        bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
        bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
        bytes[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
        bytes[96..104].copy_from_slice(&size.to_le_bytes());
        bytes[104..112].copy_from_slice(&size.to_le_bytes());
        bytes[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
        bytes
    }

    fn binding(path: &std::path::Path, digest: SecurityDigest) -> ResourceBinding {
        let display = path.to_string_lossy().replace('\\', "/");
        let display = display.strip_prefix("//?/").unwrap_or(&display).to_owned();
        ResourceBinding::new(
            display,
            ResourceIdentity::snapshot(digest).unwrap(),
        )
        .unwrap()
    }

    fn digest(fill: char) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
    }

    fn digest_bytes(bytes: &[u8]) -> SecurityDigest {
        SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
    }

    fn directory_digest(path: &std::path::Path) -> SecurityDigest {
        let mut records = records(path, path);
        records.sort();
        let mut hasher = Sha256::new();
        hasher.update(b"zen-agent-docker-snapshot-v1\0");
        for (kind, relative, bytes) in records {
            hasher.update([kind]);
            hasher.update(b"\0");
            hasher.update(relative.replace('\\', "/").as_bytes());
            hasher.update(b"\0");
            if kind == b'f' {
                hasher.update((bytes.len() as u64).to_be_bytes());
                hasher.update(Sha256::digest(&bytes));
            }
        }
        SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).unwrap()
    }

    fn records(root: &std::path::Path, directory: &std::path::Path) -> Vec<(u8, String, Vec<u8>)> {
        let mut records = Vec::new();
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                records.push((b'd', relative, Vec::new()));
                records.extend(self::records(root, &path));
            } else {
                records.push((b'f', relative, std::fs::read(path).unwrap()));
            }
        }
        records
    }

    #[cfg(windows)]
    fn protect_fixture_dacl(root: &std::path::Path) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};

        let owner = inspect_docker_service_root_policy(root)
            .unwrap()
            .service_identity;
        let sddl = format!("D:P(A;OICI;FA;;;{owner})")
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let mut descriptor = std::ptr::null_mut();
        assert_ne!(
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    1,
                    &mut descriptor,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        let wide = root
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        assert_ne!(
            unsafe { SetFileSecurityW(wide.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
            0
        );
        unsafe { LocalFree(descriptor.cast()) };
    }
}
