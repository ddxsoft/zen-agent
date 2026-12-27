//! Service-owned Docker input snapshots and output candidates.
//!
//! Directory identities are SHA-256 over `zen-agent-docker-snapshot-v1\0` followed by
//! lexicographically sorted records. A directory record is `d\0<relative-utf8>\0`; a file
//! record is `f\0<relative-utf8>\0<u64-be-size><raw-sha256>`. A single-file approved resource
//! retains the ordinary SHA-256 of its bytes. Published trees are immutable-by-contract and are
//! always revalidated before they are used.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zen_agent_domain::{
    BackendGeneration, ExecutionIdentity, PreparedResourceBinding, ResourceBinding,
    SandboxErrorCode, SandboxRuntimeError, SecurityDigest,
};

use super::{control, open_regular_file_no_follow, DockerServiceRootPolicy};

const SNAPSHOT_DOMAIN: &[u8] = b"zen-agent-docker-snapshot-v1\0";
const CONTROL_HOSTS: &[u8] = b"127.0.0.1 localhost\n::1 localhost\n";
const CONTROL_HOSTNAME: &[u8] = b"zen-sandbox\n";
const CONTROL_FILE_ENTRIES: u64 = 3;
const DOCKER_EXECUTION_OWNER_FILE: &str = ".zen-agent-execution-owner-v1.json";
const MAX_STARTUP_FILESYSTEM_ARTIFACTS: usize = 4096;
const MAX_EXECUTION_OWNER_BYTES: u64 = 4096;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DockerExecutionRootOwner {
    schema_revision: u16,
    service_instance: String,
    backend_generation: BackendGeneration,
    execution_id: ExecutionIdentity,
}

/// Inspects an existing service root so installer/bootstrap code can persist an explicit policy.
/// Runtime code must load the pinned policy instead of rediscovering it on each start.
pub fn inspect_docker_service_root_policy(
    root: &Path,
) -> Result<DockerServiceRootPolicy, SandboxRuntimeError> {
    let root = std::fs::canonicalize(root).map_err(|_| backend_unavailable())?;
    #[cfg(windows)]
    let (service_identity, allowed_write_principals) =
        control::discover_windows_path_authority(&root)?;
    #[cfg(unix)]
    let (service_identity, allowed_write_principals) = {
        use std::os::unix::fs::MetadataExt;
        let identity = std::fs::symlink_metadata(&root)
            .map_err(|_| backend_unavailable())?
            .uid()
            .to_string();
        (identity.clone(), BTreeSet::from([identity]))
    };
    Ok(DockerServiceRootPolicy {
        root,
        service_identity,
        allowed_write_principals,
    })
}

#[derive(Debug, Clone)]
pub struct DockerSnapshotRequest {
    approved: ResourceBinding,
    max_bytes: u64,
    max_files: u32,
}

impl DockerSnapshotRequest {
    pub fn new(
        approved: ResourceBinding,
        max_bytes: u64,
        max_files: u32,
    ) -> Result<Self, SandboxRuntimeError> {
        if max_bytes == 0 || max_files == 0 {
            return Err(resource_changed());
        }
        Ok(Self {
            approved,
            max_bytes,
            max_files,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DockerOutputLimits {
    max_bytes: u64,
    max_files: u32,
    max_entries: u64,
}

impl DockerOutputLimits {
    pub fn new(
        max_bytes: u64,
        max_files: u32,
        max_entries: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        if max_bytes == 0
            || max_files == 0
            || max_entries == 0
            || u64::from(max_files) > max_entries
        {
            return Err(output_limit());
        }
        Ok(Self {
            max_bytes,
            max_files,
            max_entries,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerControlMount {
    host_path: PathBuf,
    container_path: &'static str,
    read_only: bool,
    digest: SecurityDigest,
}

impl DockerControlMount {
    pub fn host_path(&self) -> &Path {
        &self.host_path
    }
    pub const fn container_path(&self) -> &'static str {
        self.container_path
    }
    pub const fn read_only(&self) -> bool {
        self.read_only
    }
}

pub struct DockerSealedSnapshot {
    root: PathBuf,
    digest: SecurityDigest,
    bindings: Vec<PreparedResourceBinding>,
    control_mounts: Vec<DockerControlMount>,
    policy: DockerServiceRootPolicy,
    authority_manifest: BTreeMap<PathBuf, SecurityDigest>,
    max_entries: u64,
}

impl DockerSealedSnapshot {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn digest(&self) -> &SecurityDigest {
        &self.digest
    }
    pub fn bindings(&self) -> &[PreparedResourceBinding] {
        &self.bindings
    }
    pub fn control_mounts(&self) -> &[DockerControlMount] {
        &self.control_mounts
    }
    pub fn revalidate(&self) -> Result<(), SandboxRuntimeError> {
        let mut current = capture_authority_manifest(&self.root, &self.policy, self.max_entries)?;
        if let Some(control_root) = self
            .control_mounts
            .first()
            .and_then(|mount| mount.host_path.parent())
        {
            current.extend(capture_authority_manifest(
                control_root,
                &self.policy,
                CONTROL_FILE_ENTRIES,
            )?);
        }
        if current != self.authority_manifest {
            return Err(resource_changed());
        }
        if digest_tree(&self.root, self.max_entries)?.0 != self.digest {
            return Err(resource_changed());
        }
        for mount in &self.control_mounts {
            if digest_file(&mount.host_path, u64::MAX)?.0 != mount.digest {
                return Err(resource_changed());
            }
        }
        Ok(())
    }

    pub(crate) fn publish_container_projection(
        &mut self,
        executable_paths: &[PathBuf],
    ) -> Result<(), SandboxRuntimeError> {
        self.revalidate()?;
        for path in executable_paths {
            let metadata = std::fs::symlink_metadata(path).map_err(|_| resource_changed())?;
            if !path.starts_with(&self.root) || !metadata.is_file() || is_link_or_reparse(&metadata)
            {
                return Err(resource_changed());
            }
        }
        set_container_projection_permissions(&self.root, executable_paths)?;
        for mount in &self.control_mounts {
            set_container_readable_file(&mount.host_path, false)?;
        }
        let mut authority_manifest =
            capture_authority_manifest(&self.root, &self.policy, self.max_entries)?;
        if let Some(control_root) = self
            .control_mounts
            .first()
            .and_then(|mount| mount.host_path.parent())
        {
            authority_manifest.extend(capture_authority_manifest(
                control_root,
                &self.policy,
                CONTROL_FILE_ENTRIES,
            )?);
        }
        self.authority_manifest = authority_manifest;
        self.revalidate()
    }

    pub(crate) fn discard(&self) -> Result<(), SandboxRuntimeError> {
        self.revalidate()?;
        let snapshot_parent = self.root.parent().ok_or_else(backend_unavailable)?;
        let execution_root = snapshot_parent.parent().ok_or_else(backend_unavailable)?;
        let docker_root = execution_root.parent().ok_or_else(backend_unavailable)?;
        if snapshot_parent.file_name().and_then(|name| name.to_str()) != Some("snapshot")
            || docker_root.file_name().and_then(|name| name.to_str()) != Some("docker")
        {
            return Err(backend_unavailable());
        }
        discard_directory(execution_root, docker_root);
        if execution_root.exists() {
            return Err(backend_unavailable());
        }
        Ok(())
    }

    pub(crate) fn stage_output_tar<R: Read>(
        &self,
        execution: &ExecutionIdentity,
        reader: R,
        limits: DockerOutputLimits,
    ) -> Result<DockerOutputCandidate, SandboxRuntimeError> {
        DockerSnapshotStore::new(self.policy.clone(), limits.max_entries)?
            .stage_output_tar(execution, reader, limits)
    }

    pub(crate) fn prepare_output_bind(&self) -> Result<PathBuf, SandboxRuntimeError> {
        let snapshot_parent = self.root.parent().ok_or_else(backend_unavailable)?;
        let execution_root = snapshot_parent.parent().ok_or_else(backend_unavailable)?;
        let output = execution_root.join("output");
        if output.exists() {
            return Err(backend_unavailable());
        }
        create_output_bind_directory(&output)?;
        verify_path_authority(&output, &self.policy)?;
        Ok(output)
    }

    pub(crate) fn discard_inputs_preserving_output(&self) -> Result<(), SandboxRuntimeError> {
        self.revalidate()?;
        let snapshot_parent = self.root.parent().ok_or_else(backend_unavailable)?;
        let execution_root = snapshot_parent.parent().ok_or_else(backend_unavailable)?;
        let control_root = execution_root.join("control");
        discard_directory(snapshot_parent, execution_root);
        if control_root.exists() {
            discard_directory(&control_root, execution_root);
        }
        let output_bind = execution_root.join("output");
        if output_bind.exists() {
            discard_directory(&output_bind, execution_root);
        }
        if snapshot_parent.exists() || control_root.exists() || output_bind.exists() {
            return Err(backend_unavailable());
        }
        Ok(())
    }
}

pub struct DockerOutputCandidate {
    source_execution_id: ExecutionIdentity,
    root: PathBuf,
    digest: SecurityDigest,
    handle_token: String,
    policy: DockerServiceRootPolicy,
    authority_manifest: BTreeMap<PathBuf, SecurityDigest>,
    max_entries: u64,
    max_total_bytes: u64,
}

impl DockerOutputCandidate {
    pub fn source_execution_id(&self) -> &ExecutionIdentity {
        &self.source_execution_id
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn digest(&self) -> &SecurityDigest {
        &self.digest
    }
    pub fn handle_token(&self) -> &str {
        &self.handle_token
    }
    pub const fn max_entries(&self) -> u64 {
        self.max_entries
    }
    pub const fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }
    pub fn revalidate(&self) -> Result<(), SandboxRuntimeError> {
        if capture_authority_manifest(&self.root, &self.policy, self.max_entries)?
            != self.authority_manifest
        {
            return Err(resource_changed());
        }
        if digest_tree(&self.root, self.max_entries)?.0 != self.digest {
            return Err(resource_changed());
        }
        Ok(())
    }

    pub(crate) fn discard(&self) -> Result<(), SandboxRuntimeError> {
        self.revalidate()?;
        let execution_root = self.root.parent().ok_or_else(backend_unavailable)?;
        let expected_root = self
            .policy
            .root
            .join("sandbox")
            .join("docker")
            .join(self.source_execution_id.to_string())
            .join("output.staging");
        if self.root != expected_root {
            return Err(resource_changed());
        }
        discard_directory(&self.root, execution_root);
        if self.root.exists() {
            return Err(backend_unavailable());
        }
        Ok(())
    }
}

pub struct DockerSnapshotStore {
    policy: DockerServiceRootPolicy,
    max_entries: u64,
    authority_digest: SecurityDigest,
}

impl DockerSnapshotStore {
    pub fn new(
        mut policy: DockerServiceRootPolicy,
        max_entries: u64,
    ) -> Result<Self, SandboxRuntimeError> {
        if max_entries == 0 || policy.root.as_os_str().is_empty() || !policy.root.is_absolute() {
            return Err(backend_unavailable());
        }
        let metadata =
            std::fs::symlink_metadata(&policy.root).map_err(|_| backend_unavailable())?;
        if !metadata.is_dir() || is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        policy.root = std::fs::canonicalize(&policy.root).map_err(|_| backend_unavailable())?;
        let authority_digest = verify_path_authority(&policy.root, &policy)?;
        Ok(Self {
            policy,
            max_entries,
            authority_digest,
        })
    }

    pub fn authority_digest(&self) -> &SecurityDigest {
        &self.authority_digest
    }

    pub(crate) fn discard_reconciled_execution(
        &self,
        execution: &ExecutionIdentity,
    ) -> Result<(), SandboxRuntimeError> {
        let execution_root = self.execution_root(execution)?;
        if !execution_root.exists() {
            return Ok(());
        }
        let docker_root = execution_root.parent().ok_or_else(backend_unavailable)?;
        let metadata =
            std::fs::symlink_metadata(&execution_root).map_err(|_| backend_unavailable())?;
        if !metadata.is_dir() || is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        capture_authority_manifest(&execution_root, &self.policy, self.max_entries)?;
        discard_directory(&execution_root, docker_root);
        if execution_root.exists() {
            return Err(backend_unavailable());
        }
        Ok(())
    }

    pub fn discover_owned_execution_roots(
        &self,
        service_instance: &str,
        generation: BackendGeneration,
    ) -> Result<BTreeSet<ExecutionIdentity>, SandboxRuntimeError> {
        if !valid_service_instance(service_instance) {
            return Err(backend_unavailable());
        }
        let docker_root = self.policy.root.join("sandbox").join("docker");
        if !docker_root.exists() {
            return Ok(BTreeSet::new());
        }
        let metadata =
            std::fs::symlink_metadata(&docker_root).map_err(|_| backend_unavailable())?;
        if !metadata.is_dir() || is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        verify_path_authority(&docker_root, &self.policy)?;
        let mut owned = BTreeSet::new();
        let mut observed = 0_usize;
        for entry in std::fs::read_dir(&docker_root).map_err(|_| backend_unavailable())? {
            observed = observed.checked_add(1).ok_or_else(backend_unavailable)?;
            if observed > MAX_STARTUP_FILESYSTEM_ARTIFACTS {
                return Err(backend_unavailable());
            }
            let entry = entry.map_err(|_| backend_unavailable())?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path).map_err(|_| backend_unavailable())?;
            if !metadata.is_dir() || is_link_or_reparse(&metadata) {
                return Err(backend_unavailable());
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| backend_unavailable())?;
            let execution_id =
                ExecutionIdentity::parse(&name).map_err(|_| backend_unavailable())?;
            capture_authority_manifest(&path, &self.policy, self.max_entries)?;
            let owner = read_execution_owner(&path.join(DOCKER_EXECUTION_OWNER_FILE))?;
            if owner.schema_revision != 1 || owner.execution_id != execution_id {
                return Err(backend_unavailable());
            }
            if owner.service_instance == service_instance {
                if owner.backend_generation != generation {
                    return Err(backend_unavailable());
                }
                owned.insert(execution_id);
            }
        }
        Ok(owned)
    }

    pub fn seal(
        &self,
        execution: &ExecutionIdentity,
        authorization_root: &Path,
        requests: &[DockerSnapshotRequest],
        max_input_bytes: u64,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        self.seal_owned(
            execution,
            authorization_root,
            requests,
            max_input_bytes,
            "legacy-snapshot-api",
            BackendGeneration::new(1).map_err(|_| backend_unavailable())?,
        )
    }

    pub fn seal_owned(
        &self,
        execution: &ExecutionIdentity,
        authorization_root: &Path,
        requests: &[DockerSnapshotRequest],
        max_input_bytes: u64,
        service_instance: &str,
        generation: BackendGeneration,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        if requests.is_empty() || max_input_bytes == 0 {
            return Err(resource_changed());
        }
        let authorization_root = canonical_directory(authorization_root)?;
        self.with_owned_staging(
            execution,
            service_instance,
            generation,
            |execution_root, staging| {
                self.seal_into(
                    &authorization_root,
                    requests,
                    max_input_bytes,
                    execution_root,
                    staging,
                )
            },
        )
    }

    /// Copies the authorization root exactly once, then binds every approved plan resource to
    /// its independently verified location inside that immutable snapshot. This supports the
    /// normal plan shape where the working directory and executable are descendants of the
    /// authorization root without copying overlapping source trees more than once.
    pub fn seal_plan_bindings(
        &self,
        execution: &ExecutionIdentity,
        authorization_root: &ResourceBinding,
        approved_bindings: &[ResourceBinding],
        max_input_bytes: u64,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        self.seal_plan_bindings_owned(
            execution,
            authorization_root,
            approved_bindings,
            max_input_bytes,
            "legacy-snapshot-api",
            BackendGeneration::new(1).map_err(|_| backend_unavailable())?,
        )
    }

    pub fn seal_plan_bindings_owned(
        &self,
        execution: &ExecutionIdentity,
        authorization_root: &ResourceBinding,
        approved_bindings: &[ResourceBinding],
        max_input_bytes: u64,
        service_instance: &str,
        generation: BackendGeneration,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        if approved_bindings.is_empty() || max_input_bytes == 0 {
            return Err(resource_changed());
        }
        let authorization_path = canonical_directory(Path::new(authorization_root.display_path()))?;
        self.with_owned_staging(
            execution,
            service_instance,
            generation,
            |execution_root, staging| {
                self.seal_plan_bindings_into(
                    &authorization_path,
                    authorization_root,
                    approved_bindings,
                    max_input_bytes,
                    execution_root,
                    staging,
                )
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn seal_mcp_write_bundle_owned(
        &self,
        execution: &ExecutionIdentity,
        bundle_binding: Option<&ResourceBinding>,
        bundle_path: &Path,
        approved_bindings: &[ResourceBinding],
        max_input_bytes: u64,
        service_instance: &str,
        generation: BackendGeneration,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        if approved_bindings.is_empty() || max_input_bytes == 0 {
            return Err(resource_changed());
        }
        let bundle_path = canonical_directory(bundle_path)?;
        let expected_bundle_digest = if let Some(bundle_binding) = bundle_binding {
            if !approved_bindings
                .iter()
                .any(|binding| binding == bundle_binding)
            {
                return Err(resource_changed());
            }
            bundle_binding
                .resource_identity()
                .content_digest()
                .ok_or_else(resource_changed)?
                .clone()
        } else {
            let (digest, bytes, _) = measure_snapshot_tree(&bundle_path)?;
            if bytes > max_input_bytes {
                return Err(resource_changed());
            }
            digest
        };
        self.with_owned_staging(
            execution,
            service_instance,
            generation,
            |execution_root, staging| {
                let max_files = u32::try_from(self.max_entries.min(u64::from(u32::MAX)))
                    .map_err(|_| resource_changed())?;
                let copied = copy_resource(
                    &bundle_path,
                    staging,
                    max_input_bytes,
                    max_files,
                    self.max_entries,
                )?;
                if copied.entries > self.max_entries || copied.digest != expected_bundle_digest {
                    return Err(resource_changed());
                }
                let tree_digest = copied.digest;
                let snapshot_parent = execution_root.join("snapshot");
                create_private_directory(&snapshot_parent)?;
                let published =
                    snapshot_parent.join(tree_digest.as_str().trim_start_matches("sha256:"));
                if published.exists() {
                    return Err(resource_changed());
                }
                std::fs::rename(staging, &published).map_err(|_| backend_unavailable())?;
                let mut prepared = Vec::with_capacity(approved_bindings.len());
                let mut handles = BTreeSet::new();
                for approved in approved_bindings {
                    let bytes = zen_agent_domain::canonical_bytes(
                        &approved.to_canonical_value(),
                    )
                    .map_err(|_| resource_changed())?;
                    let binding_digest = security_digest(bytes)?;
                    let in_snapshot = bundle_binding
                        .is_some_and(|binding| approved == binding)
                        || std::fs::canonicalize(approved.display_path())
                            .ok()
                            .is_some_and(|path| path.starts_with(&bundle_path));
                    let handle = if in_snapshot {
                        format!(
                            "docker-snapshot:v1:{}:{}:{}",
                            self.authority_digest
                                .as_str()
                                .trim_start_matches("sha256:"),
                            tree_digest.as_str().trim_start_matches("sha256:"),
                            binding_digest.as_str().trim_start_matches("sha256:")
                        )
                    } else {
                        format!(
                            "docker-live-bind:v1:{}:{}",
                            self.authority_digest
                                .as_str()
                                .trim_start_matches("sha256:"),
                            binding_digest.as_str().trim_start_matches("sha256:")
                        )
                    };
                    if !handles.insert(handle.clone()) {
                        return Err(resource_changed());
                    }
                    prepared.push(PreparedResourceBinding::new(approved.clone(), handle)?);
                }
                let control_mounts = create_control_files(execution_root, &self.policy)?;
                verify_tree_authority(execution_root, &self.policy)?;
                let mut authority_manifest =
                    capture_authority_manifest(&published, &self.policy, self.max_entries)?;
                authority_manifest.extend(capture_authority_manifest(
                    &execution_root.join("control"),
                    &self.policy,
                    CONTROL_FILE_ENTRIES,
                )?);
                Ok(DockerSealedSnapshot {
                    root: published,
                    digest: tree_digest,
                    bindings: prepared,
                    control_mounts,
                    policy: self.policy.clone(),
                    authority_manifest,
                    max_entries: self.max_entries,
                })
            },
        )
    }

    fn with_owned_staging<F>(
        &self,
        execution: &ExecutionIdentity,
        service_instance: &str,
        generation: BackendGeneration,
        seal: F,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError>
    where
        F: FnOnce(&Path, &Path) -> Result<DockerSealedSnapshot, SandboxRuntimeError>,
    {
        let execution_root = self.execution_root(execution)?;
        create_new_private_directory(&execution_root)?;
        let result = (|| {
            write_execution_owner(&execution_root, execution, service_instance, generation)?;
            verify_tree_authority(&execution_root, &self.policy)?;
            let staging = execution_root.join(format!("snapshot.staging-{}", Uuid::new_v4()));
            create_private_directory(&staging)?;
            seal(&execution_root, &staging)
        })();
        if result.is_err() {
            let docker_root = execution_root.parent().ok_or_else(backend_unavailable)?;
            discard_directory(&execution_root, docker_root);
            if !matches!(
                std::fs::symlink_metadata(&execution_root),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            ) {
                return Err(SandboxRuntimeError::from_code(
                    SandboxErrorCode::ReconcileFailed,
                ));
            }
        }
        result
    }

    fn seal_plan_bindings_into(
        &self,
        authorization_path: &Path,
        authorization_root: &ResourceBinding,
        approved_bindings: &[ResourceBinding],
        max_input_bytes: u64,
        execution_root: &Path,
        staging: &Path,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        let max_files = u32::try_from(self.max_entries.min(u64::from(u32::MAX)))
            .map_err(|_| resource_changed())?;
        let copied = copy_resource(
            authorization_path,
            staging,
            max_input_bytes,
            max_files,
            self.max_entries,
        )?;
        if copied.entries > self.max_entries
            || copied.digest
                != *authorization_root
                    .resource_identity()
                    .content_digest()
                    .ok_or_else(resource_changed)?
        {
            return Err(resource_changed());
        }

        let mut relative_bindings = Vec::with_capacity(approved_bindings.len());
        let mut destinations = BTreeSet::new();
        for approved in approved_bindings {
            let source = Path::new(approved.display_path());
            let canonical = std::fs::canonicalize(source).map_err(|_| filesystem_escape())?;
            let relative = if canonical == authorization_path {
                PathBuf::new()
            } else {
                approved_relative_path(authorization_path, source)?
            };
            let destination_key = if relative.as_os_str().is_empty() {
                "<authorization-root>".to_owned()
            } else {
                collision_key(&relative)?
            };
            if !destinations.insert(destination_key) {
                return Err(resource_changed());
            }
            let copied_path = if relative.as_os_str().is_empty() {
                staging.to_path_buf()
            } else {
                staging.join(&relative)
            };
            let observed = digest_resource(&copied_path, self.max_entries)?;
            let expected = approved
                .resource_identity()
                .content_digest()
                .ok_or_else(resource_changed)?;
            if &observed != expected {
                return Err(resource_changed());
            }
            relative_bindings.push((approved.clone(), relative));
        }
        if !relative_bindings
            .iter()
            .any(|(binding, _)| binding == authorization_root)
        {
            return Err(resource_changed());
        }

        let tree_digest = copied.digest;
        let snapshot_parent = execution_root.join("snapshot");
        create_private_directory(&snapshot_parent)?;
        let published = snapshot_parent.join(tree_digest.as_str().trim_start_matches("sha256:"));
        if published.exists() {
            return Err(resource_changed());
        }
        std::fs::rename(staging, &published).map_err(|_| backend_unavailable())?;
        let mut prepared = Vec::with_capacity(relative_bindings.len());
        for (approved, relative) in relative_bindings {
            let path_digest = security_digest(relative.to_string_lossy().as_bytes())?;
            prepared.push(PreparedResourceBinding::new(
                approved,
                format!(
                    "docker-snapshot:v1:{}:{}:{}",
                    self.authority_digest.as_str().trim_start_matches("sha256:"),
                    tree_digest.as_str().trim_start_matches("sha256:"),
                    path_digest.as_str().trim_start_matches("sha256:")
                ),
            )?);
        }
        let control_mounts = create_control_files(execution_root, &self.policy)?;
        verify_tree_authority(execution_root, &self.policy)?;
        let mut authority_manifest =
            capture_authority_manifest(&published, &self.policy, self.max_entries)?;
        authority_manifest.extend(capture_authority_manifest(
            &execution_root.join("control"),
            &self.policy,
            CONTROL_FILE_ENTRIES,
        )?);
        Ok(DockerSealedSnapshot {
            root: published,
            digest: tree_digest,
            bindings: prepared,
            control_mounts,
            policy: self.policy.clone(),
            authority_manifest,
            max_entries: self.max_entries,
        })
    }

    fn seal_into(
        &self,
        authorization_root: &Path,
        requests: &[DockerSnapshotRequest],
        max_input_bytes: u64,
        execution_root: &Path,
        staging: &Path,
    ) -> Result<DockerSealedSnapshot, SandboxRuntimeError> {
        let mut total_bytes = 0_u64;
        let mut total_entries = 0_u64;
        let mut destinations = BTreeSet::new();
        let mut prepared = Vec::with_capacity(requests.len());
        let mut relative_bindings = Vec::with_capacity(requests.len());
        for request in requests {
            let source = Path::new(request.approved.display_path());
            let relative = approved_relative_path(authorization_root, source)?;
            let collision = collision_key(&relative)?;
            if !destinations.insert(collision) {
                return Err(resource_changed());
            }
            let destination = staging.join(&relative);
            let remaining_bytes = max_input_bytes
                .checked_sub(total_bytes)
                .ok_or_else(resource_changed)?;
            let remaining_entries = self
                .max_entries
                .checked_sub(total_entries)
                .ok_or_else(resource_changed)?;
            let stats = copy_resource(
                source,
                &destination,
                request.max_bytes.min(remaining_bytes),
                request.max_files,
                remaining_entries,
            )?;
            total_bytes = total_bytes
                .checked_add(stats.bytes)
                .ok_or_else(resource_changed)?;
            total_entries = total_entries
                .checked_add(stats.entries)
                .ok_or_else(resource_changed)?;
            if total_bytes > max_input_bytes || total_entries > self.max_entries {
                return Err(resource_changed());
            }
            let expected = request
                .approved
                .resource_identity()
                .content_digest()
                .ok_or_else(resource_changed)?;
            if &stats.digest != expected {
                return Err(resource_changed());
            }
            relative_bindings.push((request.approved.clone(), relative));
        }
        let (tree_digest, _, _) = digest_tree(staging, self.max_entries)?;
        let snapshot_parent = execution_root.join("snapshot");
        create_private_directory(&snapshot_parent)?;
        let published = snapshot_parent.join(tree_digest.as_str().trim_start_matches("sha256:"));
        if published.exists() {
            return Err(resource_changed());
        }
        std::fs::rename(staging, &published).map_err(|_| backend_unavailable())?;
        for (approved, relative) in relative_bindings {
            let path_digest = security_digest(relative.to_string_lossy().as_bytes())?;
            prepared.push(PreparedResourceBinding::new(
                approved,
                format!(
                    "docker-snapshot:v1:{}:{}:{}",
                    self.authority_digest.as_str().trim_start_matches("sha256:"),
                    tree_digest.as_str().trim_start_matches("sha256:"),
                    path_digest.as_str().trim_start_matches("sha256:")
                ),
            )?);
        }
        let control_mounts = create_control_files(execution_root, &self.policy)?;
        verify_tree_authority(execution_root, &self.policy)?;
        let mut authority_manifest =
            capture_authority_manifest(&published, &self.policy, self.max_entries)?;
        authority_manifest.extend(capture_authority_manifest(
            &execution_root.join("control"),
            &self.policy,
            CONTROL_FILE_ENTRIES,
        )?);
        Ok(DockerSealedSnapshot {
            root: published,
            digest: tree_digest,
            bindings: prepared,
            control_mounts,
            policy: self.policy.clone(),
            authority_manifest,
            max_entries: self.max_entries,
        })
    }

    pub fn stage_output_tar<R: Read>(
        &self,
        execution: &ExecutionIdentity,
        reader: R,
        limits: DockerOutputLimits,
    ) -> Result<DockerOutputCandidate, SandboxRuntimeError> {
        let execution_root = self.execution_root(execution)?;
        create_private_directory(&execution_root)?;
        verify_execution_root_excluding_container_output(&execution_root, &self.policy)?;
        let staging = execution_root.join(format!("output.staging-{}", Uuid::new_v4()));
        create_private_directory(&staging)?;
        let result = extract_validated_tar(reader, &staging, limits).and_then(|digest| {
            let published = execution_root.join("output.staging");
            if published.exists() {
                return Err(output_limit());
            }
            std::fs::rename(&staging, &published).map_err(|_| backend_unavailable())?;
            verify_tree_authority(&published, &self.policy)?;
            let authority_manifest =
                capture_authority_manifest(&published, &self.policy, limits.max_entries)?;
            Ok(DockerOutputCandidate {
                source_execution_id: execution.clone(),
                root: published,
                handle_token: format!(
                    "docker-output:v1:{}:{}",
                    self.authority_digest.as_str().trim_start_matches("sha256:"),
                    digest.as_str().trim_start_matches("sha256:")
                ),
                digest,
                policy: self.policy.clone(),
                authority_manifest,
                max_entries: limits.max_entries,
                max_total_bytes: limits.max_bytes,
            })
        });
        if result.is_err() {
            discard_directory(&staging, &execution_root);
        }
        result
    }

    fn execution_root(
        &self,
        execution: &ExecutionIdentity,
    ) -> Result<PathBuf, SandboxRuntimeError> {
        let sandbox_root = self.policy.root.join("sandbox").join("docker");
        create_private_directory(&self.policy.root.join("sandbox"))?;
        create_private_directory(&sandbox_root)?;
        Ok(sandbox_root.join(execution.to_string()))
    }
}

fn verify_execution_root_excluding_container_output(
    execution_root: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<(), SandboxRuntimeError> {
    verify_path_authority(execution_root, policy)?;
    for entry in std::fs::read_dir(execution_root).map_err(|_| backend_unavailable())? {
        let entry = entry.map_err(|_| backend_unavailable())?;
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| backend_unavailable())?;
        if is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        // The closed one-shot bind is created mode 0o777 so uid 65532 can write.
        // Docker 28 then materializes those files with a host ACL this service
        // root does not admit. The export is re-staged from the tar; the bind
        // itself is not an authority input.
        if entry.file_name() == "output" {
            if !metadata.is_dir() {
                return Err(backend_unavailable());
            }
            continue;
        }
        verify_tree_authority(&path, policy)?;
    }
    Ok(())
}

fn verify_path_authority(
    path: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    #[cfg(windows)]
    {
        control::verify_windows_path_authority(path, policy)
    }
    #[cfg(unix)]
    {
        control::verify_unix_path_authority(path, policy)
    }
}

fn verify_tree_authority(
    root: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<(), SandboxRuntimeError> {
    verify_path_authority(root, policy)?;
    if root.is_dir() {
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(&directory).map_err(|_| backend_unavailable())? {
                let entry = entry.map_err(|_| backend_unavailable())?;
                let path = entry.path();
                verify_path_authority(&path, policy)?;
                let metadata =
                    std::fs::symlink_metadata(&path).map_err(|_| backend_unavailable())?;
                if metadata.is_dir() {
                    pending.push(path);
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn capture_authority_manifest(
    root: &Path,
    policy: &DockerServiceRootPolicy,
    max_entries: u64,
) -> Result<BTreeMap<PathBuf, SecurityDigest>, SandboxRuntimeError> {
    let mut manifest = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    let mut entries = 0_u64;
    while let Some(path) = pending.pop() {
        let identity = verify_path_authority(&path, policy)?;
        manifest.insert(path.clone(), identity);
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| resource_changed())?;
        if metadata.is_dir() {
            for child in std::fs::read_dir(&path).map_err(|_| resource_changed())? {
                entries = entries.checked_add(1).ok_or_else(resource_changed)?;
                if entries > max_entries {
                    return Err(resource_changed());
                }
                pending.push(child.map_err(|_| resource_changed())?.path());
            }
        }
    }
    Ok(manifest)
}

struct CopyStats {
    bytes: u64,
    entries: u64,
    digest: SecurityDigest,
}

fn copy_resource(
    source: &Path,
    destination: &Path,
    max_bytes: u64,
    max_files: u32,
    max_entries: u64,
) -> Result<CopyStats, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(source).map_err(|_| resource_changed())?;
    if is_link_or_reparse(&metadata) {
        return Err(resource_changed());
    }
    if metadata.is_file() {
        if max_files < 1 || max_entries < 1 {
            return Err(resource_changed());
        }
        if let Some(parent) = destination.parent() {
            create_private_parent_directories(parent)?;
        }
        let (digest, bytes) = copy_regular_file(source, destination, max_bytes)?;
        return Ok(CopyStats {
            bytes,
            entries: 1,
            digest,
        });
    }
    if !metadata.is_dir() {
        return Err(resource_changed());
    }
    create_private_directory(destination)?;
    copy_directory(source, destination, max_bytes, max_files, max_entries)
}

fn copy_directory(
    source: &Path,
    destination: &Path,
    max_bytes: u64,
    max_files: u32,
    max_entries: u64,
) -> Result<CopyStats, SandboxRuntimeError> {
    let mut pending = vec![(source.to_path_buf(), PathBuf::new())];
    let mut records = Vec::new();
    let mut bytes = 0_u64;
    let mut files = 0_u32;
    let mut entries = 0_u64;
    let mut collisions = BTreeSet::new();
    while let Some((directory, relative_directory)) = pending.pop() {
        for child in std::fs::read_dir(&directory).map_err(|_| resource_changed())? {
            let child = child.map_err(|_| resource_changed())?;
            entries = entries.checked_add(1).ok_or_else(resource_changed)?;
            if entries > max_entries {
                return Err(resource_changed());
            }
            let name = child.file_name();
            let relative = relative_directory.join(name);
            validate_relative_path(&relative)?;
            if !collisions.insert(collision_key(&relative)?) {
                return Err(resource_changed());
            }
            let child_source = child.path();
            let metadata =
                std::fs::symlink_metadata(&child_source).map_err(|_| resource_changed())?;
            if is_link_or_reparse(&metadata) {
                return Err(resource_changed());
            }
            if metadata.is_dir() {
                create_private_directory(&destination.join(&relative))?;
                records.push(TreeRecord::Directory(relative.clone()));
                pending.push((child_source, relative));
            } else if metadata.is_file() {
                files = files.checked_add(1).ok_or_else(resource_changed)?;
                if files > max_files {
                    return Err(resource_changed());
                }
                let remaining = max_bytes.checked_sub(bytes).ok_or_else(resource_changed)?;
                let (digest, copied) =
                    copy_regular_file(&child_source, &destination.join(&relative), remaining)?;
                bytes = bytes.checked_add(copied).ok_or_else(resource_changed)?;
                records.push(TreeRecord::File(relative, copied, digest));
            } else {
                return Err(resource_changed());
            }
        }
    }
    records.sort_by(|left, right| snapshot_record_key(left).cmp(&snapshot_record_key(right)));
    Ok(CopyStats {
        bytes,
        entries,
        digest: digest_records(&records)?,
    })
}

fn copy_regular_file(
    source: &Path,
    destination: &Path,
    max_bytes: u64,
) -> Result<(SecurityDigest, u64), SandboxRuntimeError> {
    let before = std::fs::symlink_metadata(source).map_err(|_| resource_changed())?;
    if !before.is_file() || before.file_type().is_symlink() || before.len() > max_bytes {
        return Err(resource_changed());
    }
    let mut input = open_regular_file_no_follow(source).map_err(|_| resource_changed())?;
    reject_hardlinks(&before, &input)?;
    let opened = input.metadata().map_err(|_| resource_changed())?;
    let identity_before = opened_file_identity(&input)?;
    if !same_identity(&before, &opened) {
        return Err(resource_changed());
    }
    if let Some(parent) = destination.parent() {
        create_private_parent_directories(parent)?;
    }
    let mut output = create_private_file(destination)?;
    let mut hasher = Sha256::new();
    let mut copied = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = input.read(&mut buffer).map_err(|_| resource_changed())?;
        if read == 0 {
            break;
        }
        copied = copied
            .checked_add(u64::try_from(read).map_err(|_| resource_changed())?)
            .ok_or_else(resource_changed)?;
        if copied > max_bytes {
            return Err(resource_changed());
        }
        hasher.update(&buffer[..read]);
        output
            .write_all(&buffer[..read])
            .map_err(|_| backend_unavailable())?;
    }
    output.sync_all().map_err(|_| backend_unavailable())?;
    let opened_after = input.metadata().map_err(|_| resource_changed())?;
    let path_after = std::fs::symlink_metadata(source).map_err(|_| resource_changed())?;
    let identity_after = opened_file_identity(&input)?;
    let path_file = open_regular_file_no_follow(source).map_err(|_| resource_changed())?;
    let path_identity = opened_file_identity(&path_file)?;
    if copied != before.len()
        || !same_identity(&opened, &opened_after)
        || !same_identity(&opened_after, &path_after)
        || identity_before != identity_after
        || identity_after != path_identity
    {
        return Err(resource_changed());
    }
    Ok((security_digest_bytes(hasher.finalize().as_slice())?, copied))
}

enum TreeRecord {
    Directory(PathBuf),
    File(PathBuf, u64, SecurityDigest),
}

fn snapshot_record_key(record: &TreeRecord) -> (u8, String) {
    match record {
        TreeRecord::Directory(path) => (b'd', snapshot_record_path(path)),
        TreeRecord::File(path, ..) => (b'f', snapshot_record_path(path)),
    }
}

fn snapshot_record_path(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn digest_records(records: &[TreeRecord]) -> Result<SecurityDigest, SandboxRuntimeError> {
    let mut hasher = Sha256::new();
    hasher.update(SNAPSHOT_DOMAIN);
    for record in records {
        match record {
            TreeRecord::Directory(path) => {
                hasher.update(b"d\0");
                hasher.update(normalized_path_bytes(path)?);
                hasher.update(b"\0");
            }
            TreeRecord::File(path, size, digest) => {
                hasher.update(b"f\0");
                hasher.update(normalized_path_bytes(path)?);
                hasher.update(b"\0");
                hasher.update(size.to_be_bytes());
                hasher.update(hex_digest_bytes(digest)?);
            }
        }
    }
    security_digest_bytes(hasher.finalize().as_slice())
}

/// Returns None when the tree exceeds the byte budget. Invalid resources
/// remain errors, including files that change while being read.
pub fn bounded_snapshot_digest(
    root: &Path,
    max_bytes: u64,
) -> Result<Option<SecurityDigest>, SandboxRuntimeError> {
    try_directory_digest(root, 10_000, max_bytes)?
        .map(|(records, _, _)| digest_records(&records))
        .transpose()
}

pub fn measure_snapshot_tree(
    root: &Path,
) -> Result<(SecurityDigest, u64, u64), SandboxRuntimeError> {
    digest_tree(root, 10_000)
}

/// Stage an entire workspace or an explicit set of relative files. Source
/// directories stay open during traversal, so replacing a parent with a
/// symlink cannot redirect a pending read outside the approved workspace.
pub fn copy_bounded_snapshot_inputs(
    root: &Path,
    destination: &Path,
    relative_files: Option<&[PathBuf]>,
    max_bytes: u64,
    max_entries: u64,
) -> Result<(), SandboxRuntimeError> {
    if max_bytes == 0 || max_entries == 0 {
        return Err(resource_changed());
    }
    let root = canonical_directory(root)?;
    let destination = canonical_directory(destination)?;
    let root_handle = open_snapshot_directory(&root)?;
    let mut remaining = max_bytes;
    let mut entries = 0_u64;
    let mut seen = BTreeSet::new();
    if let Some(relative_files) = relative_files {
        for relative in relative_files {
            validate_relative_path(relative)?;
            if !seen.insert(collision_key(relative)?) {
                return Err(resource_changed());
            }
            let input = open_snapshot_relative_file(&root_handle, &root, relative)?;
            let target = destination.join(relative);
            let copied = copy_snapshot_open_file(input, &target, remaining)?;
            remaining = remaining.checked_sub(copied).ok_or_else(resource_changed)?;
            entries = entries.checked_add(1).ok_or_else(resource_changed)?;
            if entries > max_entries {
                return Err(resource_changed());
            }
        }
    } else {
        let root_directory = Arc::new(SnapshotSourceDirectory {
            handle: root_handle,
            path: root,
            _parent: None,
        });
        let mut pending = vec![(root_directory, PathBuf::new())];
        while let Some((directory, relative_directory)) = pending.pop() {
            for child in read_snapshot_directory(&directory.handle, &directory.path)? {
                let name = child.map_err(|_| resource_changed())?.file_name();
                let relative = relative_directory.join(&name);
                validate_relative_path(&relative)?;
                if !seen.insert(collision_key(&relative)?) {
                    return Err(resource_changed());
                }
                entries = entries.checked_add(1).ok_or_else(resource_changed)?;
                if entries > max_entries {
                    return Err(resource_changed());
                }
                let child_path = directory.path.join(&name);
                if let Ok(child_handle) =
                    open_snapshot_child_directory(&directory.handle, &child_path, &name)
                {
                    create_private_directory(&destination.join(&relative))?;
                    pending.push((
                        Arc::new(SnapshotSourceDirectory {
                            handle: child_handle,
                            path: child_path,
                            _parent: Some(directory.clone()),
                        }),
                        relative,
                    ));
                } else {
                    let input = open_snapshot_child_file(&directory.handle, &child_path, &name)?;
                    let copied =
                        copy_snapshot_open_file(input, &destination.join(&relative), remaining)?;
                    remaining = remaining.checked_sub(copied).ok_or_else(resource_changed)?;
                }
            }
        }
    }
    Ok(())
}

struct SnapshotSourceDirectory {
    handle: File,
    path: PathBuf,
    // On Windows, keeping each ancestor open without FILE_SHARE_DELETE pins
    // the path used by ReadDir and child opens.
    _parent: Option<Arc<SnapshotSourceDirectory>>,
}

fn copy_snapshot_open_file(
    mut input: File,
    destination: &Path,
    max_bytes: u64,
) -> Result<u64, SandboxRuntimeError> {
    let before = input.metadata().map_err(|_| resource_changed())?;
    if !before.is_file() || before.len() > max_bytes {
        return Err(resource_changed());
    }
    reject_hardlinks(&before, &input)?;
    let identity = opened_file_identity(&input)?;
    if let Some(parent) = destination.parent() {
        create_private_parent_directories(parent)?;
    }
    let mut output = create_private_file(destination)?;
    let mut copied = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = input.read(&mut buffer).map_err(|_| resource_changed())?;
        if read == 0 {
            break;
        }
        copied = copied
            .checked_add(u64::try_from(read).map_err(|_| resource_changed())?)
            .ok_or_else(resource_changed)?;
        if copied > max_bytes {
            return Err(resource_changed());
        }
        output
            .write_all(&buffer[..read])
            .map_err(|_| backend_unavailable())?;
    }
    output.sync_all().map_err(|_| backend_unavailable())?;
    let after = input.metadata().map_err(|_| resource_changed())?;
    if copied != before.len()
        || !same_identity(&before, &after)
        || identity != opened_file_identity(&input)?
    {
        return Err(resource_changed());
    }
    Ok(copied)
}

fn open_snapshot_relative_file(
    root_handle: &File,
    root: &Path,
    relative: &Path,
) -> Result<File, SandboxRuntimeError> {
    let mut directory = root_handle.try_clone().map_err(|_| resource_changed())?;
    let mut held_parents = Vec::new();
    let mut directory_path = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(filesystem_escape());
        };
        let child_path = directory_path.join(name);
        if components.peek().is_none() {
            return open_snapshot_child_file(&directory, &child_path, name);
        }
        let child_directory = open_snapshot_child_directory(&directory, &child_path, name)?;
        held_parents.push(directory);
        directory = child_directory;
        directory_path = child_path;
    }
    Err(filesystem_escape())
}

fn open_snapshot_directory(path: &Path) -> Result<File, SandboxRuntimeError> {
    crate::filesystem_access::handles::open_directory(path).map_err(|_| resource_changed())
}
fn open_snapshot_child_directory(
    parent: &File,
    path: &Path,
    name: &std::ffi::OsStr,
) -> Result<File, SandboxRuntimeError> {
    crate::filesystem_access::handles::open_child_directory(parent, path, name)
        .map_err(|_| resource_changed())
}
fn open_snapshot_child_file(
    parent: &File,
    path: &Path,
    name: &std::ffi::OsStr,
) -> Result<File, SandboxRuntimeError> {
    crate::filesystem_access::handles::open_child_file(parent, path, name)
        .map_err(|_| resource_changed())
}
fn read_snapshot_directory(
    directory: &File,
    path: &Path,
) -> Result<std::fs::ReadDir, SandboxRuntimeError> {
    crate::filesystem_access::handles::read_directory(directory, path)
        .map_err(|_| resource_changed())
}

pub(crate) fn digest_tree(
    root: &Path,
    max_entries: u64,
) -> Result<(SecurityDigest, u64, u64), SandboxRuntimeError> {
    let stats = copy_directory_digest_only(root, max_entries, u64::MAX)?;
    Ok((digest_records(&stats.0)?, stats.1, stats.2))
}

pub(crate) fn digest_tree_bounded(
    root: &Path,
    max_entries: u64,
    max_bytes: u64,
) -> Result<(SecurityDigest, u64, u64), SandboxRuntimeError> {
    let stats = copy_directory_digest_only(root, max_entries, max_bytes)?;
    Ok((digest_records(&stats.0)?, stats.1, stats.2))
}

pub(crate) fn preview_tree_files(
    root: &Path,
    max_entries: u64,
) -> Result<Vec<(String, SecurityDigest, u64)>, SandboxRuntimeError> {
    let (records, _, _) = copy_directory_digest_only(root, max_entries, u64::MAX)?;
    records
        .into_iter()
        .filter_map(|record| match record {
            TreeRecord::Directory(_) => None,
            TreeRecord::File(path, size, digest) => Some(
                path.to_str()
                    .map(|path| (path.replace('\\', "/"), digest, size))
                    .ok_or_else(resource_changed),
            ),
        })
        .collect()
}

fn copy_directory_digest_only(
    root: &Path,
    max_entries: u64,
    max_bytes: u64,
) -> Result<(Vec<TreeRecord>, u64, u64), SandboxRuntimeError> {
    try_directory_digest(root, max_entries, max_bytes)?.ok_or_else(resource_changed)
}

fn try_directory_digest(
    root: &Path,
    max_entries: u64,
    max_bytes: u64,
) -> Result<Option<(Vec<TreeRecord>, u64, u64)>, SandboxRuntimeError> {
    let mut pending = vec![(root.to_path_buf(), PathBuf::new())];
    let mut records = Vec::new();
    let mut bytes = 0_u64;
    let mut entries = 0_u64;
    let mut collisions = BTreeSet::new();
    while let Some((directory, relative_directory)) = pending.pop() {
        for child in std::fs::read_dir(&directory).map_err(|_| resource_changed())? {
            let child = child.map_err(|_| resource_changed())?;
            let relative = relative_directory.join(child.file_name());
            validate_relative_path(&relative)?;
            if !collisions.insert(collision_key(&relative)?) {
                return Err(resource_changed());
            }
            let metadata =
                std::fs::symlink_metadata(child.path()).map_err(|_| resource_changed())?;
            entries = entries.checked_add(1).ok_or_else(resource_changed)?;
            if entries > max_entries || is_link_or_reparse(&metadata) {
                return Err(resource_changed());
            }
            if metadata.is_dir() {
                records.push(TreeRecord::Directory(relative.clone()));
                pending.push((child.path(), relative));
            } else if metadata.is_file() {
                let remaining = max_bytes.checked_sub(bytes).ok_or_else(resource_changed)?;
                if metadata.len() > remaining {
                    return Ok(None);
                }
                let (digest, size) = digest_file(&child.path(), remaining)?;
                bytes = bytes.checked_add(size).ok_or_else(resource_changed)?;
                records.push(TreeRecord::File(relative, size, digest));
            } else {
                return Err(resource_changed());
            }
        }
    }
    records.sort_by(|left, right| snapshot_record_key(left).cmp(&snapshot_record_key(right)));
    Ok(Some((records, bytes, entries)))
}

fn digest_file(path: &Path, max_bytes: u64) -> Result<(SecurityDigest, u64), SandboxRuntimeError> {
    let mut file = open_regular_file_no_follow(path).map_err(|_| resource_changed())?;
    let metadata = file.metadata().map_err(|_| resource_changed())?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(resource_changed());
    }
    reject_hardlinks(&metadata, &file)?;
    let mut hasher = Sha256::new();
    let mut bytes = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|_| resource_changed())?;
        if read == 0 {
            break;
        }
        bytes = bytes
            .checked_add(read as u64)
            .ok_or_else(resource_changed)?;
        if bytes > max_bytes {
            return Err(resource_changed());
        }
        hasher.update(&buffer[..read]);
    }
    Ok((security_digest_bytes(hasher.finalize().as_slice())?, bytes))
}

fn digest_resource(path: &Path, max_entries: u64) -> Result<SecurityDigest, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| resource_changed())?;
    if is_link_or_reparse(&metadata) {
        return Err(resource_changed());
    }
    if metadata.is_file() {
        return digest_file(path, u64::MAX).map(|value| value.0);
    }
    if metadata.is_dir() {
        return digest_tree(path, max_entries).map(|value| value.0);
    }
    Err(resource_changed())
}

fn strip_docker_cp_output_prefix(path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Normal(name)) if name == "output" => {
            let rest = parts.collect::<PathBuf>();
            if rest.as_os_str().is_empty() {
                None
            } else {
                Some(rest)
            }
        }
        _ => Some(path.to_path_buf()),
    }
}

fn extract_validated_tar<R: Read>(
    reader: R,
    staging: &Path,
    limits: DockerOutputLimits,
) -> Result<SecurityDigest, SandboxRuntimeError> {
    let mut archive = tar::Archive::new(reader);
    let mut paths = BTreeSet::new();
    let mut files = 0_u32;
    let mut entries = 0_u64;
    let mut bytes = 0_u64;
    let mut materialized_directories = BTreeSet::new();
    for entry in archive.entries().map_err(|_| output_limit())? {
        let mut entry = entry.map_err(|_| output_limit())?;
        let raw_path = entry.path().map_err(|_| output_limit())?.into_owned();
        // `docker cp <id>:/output -` archives the directory name. The workspace
        // file is `result.txt`, not `output/result.txt`.
        let Some(path) = strip_docker_cp_output_prefix(&raw_path) else {
            continue;
        };
        entries = entries.checked_add(1).ok_or_else(output_limit)?;
        if entries > limits.max_entries {
            return Err(output_limit());
        }
        validate_relative_path(&path).map_err(|_| output_limit())?;
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|parent| !parent.as_os_str().is_empty())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let key = collision_key(parent).map_err(|_| output_limit())?;
            if materialized_directories.insert(key.clone()) {
                entries = entries.checked_add(1).ok_or_else(output_limit)?;
                if entries > limits.max_entries || paths.contains(&key) {
                    return Err(output_limit());
                }
                create_private_directory(&staging.join(parent))?;
            }
        }
        let path_key = collision_key(&path).map_err(|_| output_limit())?;
        if !paths.insert(path_key.clone()) || materialized_directories.contains(&path_key) {
            return Err(output_limit());
        }
        let target = staging.join(&path);
        if entry.header().entry_type().is_dir() {
            materialized_directories.insert(path_key);
            create_private_directory(&target)?;
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(output_limit());
        }
        files = files.checked_add(1).ok_or_else(output_limit)?;
        let size = entry.header().size().map_err(|_| output_limit())?;
        bytes = bytes.checked_add(size).ok_or_else(output_limit)?;
        if files > limits.max_files || bytes > limits.max_bytes {
            return Err(output_limit());
        }
        if let Some(parent) = target.parent() {
            create_private_directory(parent)?;
        }
        let mut output = create_private_file(&target)?;
        let copied = std::io::copy(&mut entry, &mut output).map_err(|_| output_limit())?;
        if copied != size {
            return Err(output_limit());
        }
        output.sync_all().map_err(|_| backend_unavailable())?;
    }
    digest_tree(staging, limits.max_entries).map(|value| value.0)
}

fn create_control_files(
    execution_root: &Path,
    policy: &DockerServiceRootPolicy,
) -> Result<Vec<DockerControlMount>, SandboxRuntimeError> {
    let control = execution_root.join("control");
    if control.exists() {
        return Err(backend_unavailable());
    }
    let staging = execution_root.join(format!("control.staging-{}", Uuid::new_v4()));
    create_private_directory(&staging)?;
    let definitions = [
        ("hosts", "/etc/hosts", CONTROL_HOSTS),
        ("hostname", "/etc/hostname", CONTROL_HOSTNAME),
        ("resolv.conf", "/etc/resolv.conf", b"" as &[u8]),
    ];
    let result: Result<(), SandboxRuntimeError> = (|| {
        for (name, _, bytes) in definitions {
            let path = staging.join(name);
            let mut file = create_private_file(&path)?;
            file.write_all(bytes).map_err(|_| backend_unavailable())?;
            file.sync_all().map_err(|_| backend_unavailable())?;
            set_read_only(&path)?;
        }
        std::fs::rename(&staging, &control).map_err(|_| backend_unavailable())?;
        Ok(())
    })();
    if result.is_err() {
        discard_directory(&staging, execution_root);
        return Err(backend_unavailable());
    }
    let mut mounts = Vec::new();
    for (name, target, bytes) in definitions {
        let path = control.join(name);
        mounts.push(DockerControlMount {
            host_path: path,
            container_path: target,
            read_only: true,
            digest: security_digest(bytes)?,
        });
        verify_path_authority(
            mounts.last().expect("mount was appended").host_path(),
            policy,
        )?;
    }
    Ok(mounts)
}

fn approved_relative_path(
    authorization_root: &Path,
    source: &Path,
) -> Result<PathBuf, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(source).map_err(|_| filesystem_escape())?;
    if is_link_or_reparse(&metadata) {
        return Err(resource_changed());
    }
    let canonical = std::fs::canonicalize(source).map_err(|_| filesystem_escape())?;
    let relative = canonical
        .strip_prefix(authorization_root)
        .map_err(|_| filesystem_escape())?
        .to_path_buf();
    if relative.as_os_str().is_empty() {
        return Err(filesystem_escape());
    }
    validate_relative_path(&relative)?;
    Ok(relative)
}

fn canonical_directory(path: &Path) -> Result<PathBuf, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| filesystem_escape())?;
    if !metadata.is_dir() || is_link_or_reparse(&metadata) {
        return Err(filesystem_escape());
    }
    std::fs::canonicalize(path).map_err(|_| filesystem_escape())
}

fn validate_relative_path(path: &Path) -> Result<(), SandboxRuntimeError> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err(filesystem_escape());
    }
    for component in path.components() {
        match component {
            Component::Normal(value) => {
                let value = value.to_str().ok_or_else(filesystem_escape)?;
                if value.is_empty()
                    || value == "."
                    || value == ".."
                    || value.contains(':')
                    || value.chars().any(char::is_control)
                {
                    return Err(filesystem_escape());
                }
            }
            _ => return Err(filesystem_escape()),
        }
    }
    Ok(())
}

fn collision_key(path: &Path) -> Result<String, SandboxRuntimeError> {
    validate_relative_path(path)?;
    Ok(path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
        .collect::<Vec<_>>()
        .join("/"))
}

fn normalized_path_bytes(path: &Path) -> Result<Vec<u8>, SandboxRuntimeError> {
    validate_relative_path(path)?;
    Ok(path
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
        .into_bytes())
}

fn create_output_bind_directory(path: &Path) -> Result<(), SandboxRuntimeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o777)
            .create(path)
            .map_err(|_| backend_unavailable())?;
    }
    #[cfg(windows)]
    std::fs::create_dir(path).map_err(|_| backend_unavailable())?;
    Ok(())
}

pub(crate) fn create_private_directory(path: &Path) -> Result<(), SandboxRuntimeError> {
    if path.exists() {
        let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
        if !metadata.is_dir() || is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|_| backend_unavailable())
    }
    #[cfg(windows)]
    {
        std::fs::create_dir(path).map_err(|_| backend_unavailable())
    }
}

fn create_private_parent_directories(path: &Path) -> Result<(), SandboxRuntimeError> {
    let mut missing = Vec::new();
    let mut current = path;
    loop {
        if current.exists() {
            let metadata = std::fs::symlink_metadata(current).map_err(|_| backend_unavailable())?;
            if !metadata.is_dir() || is_link_or_reparse(&metadata) {
                return Err(backend_unavailable());
            }
            break;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        missing.push(current.to_path_buf());
        current = parent;
    }
    for directory in missing.into_iter().rev() {
        create_private_directory(&directory)?;
    }
    Ok(())
}

pub(crate) fn create_new_private_directory(path: &Path) -> Result<(), SandboxRuntimeError> {
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(windows)]
    let result = std::fs::create_dir(path);
    result.map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            SandboxRuntimeError::from_code(SandboxErrorCode::ReconcileFailed)
        } else {
            backend_unavailable()
        }
    })
}

fn write_execution_owner(
    execution_root: &Path,
    execution_id: &ExecutionIdentity,
    service_instance: &str,
    backend_generation: BackendGeneration,
) -> Result<(), SandboxRuntimeError> {
    if !valid_service_instance(service_instance) {
        return Err(backend_unavailable());
    }
    let bytes = serde_json::to_vec(&DockerExecutionRootOwner {
        schema_revision: 1,
        service_instance: service_instance.to_owned(),
        backend_generation,
        execution_id: execution_id.clone(),
    })
    .map_err(|_| backend_unavailable())?;
    if bytes.len() as u64 > MAX_EXECUTION_OWNER_BYTES {
        return Err(backend_unavailable());
    }
    let marker = execution_root.join(DOCKER_EXECUTION_OWNER_FILE);
    let mut file = create_private_file(&marker)?;
    if file.write_all(&bytes).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = std::fs::remove_file(marker);
        return Err(backend_unavailable());
    }
    #[cfg(unix)]
    sync_owner_directories(execution_root)?;
    Ok(())
}

#[cfg(unix)]
fn sync_owner_directories(execution_root: &Path) -> Result<(), SandboxRuntimeError> {
    let parent = execution_root.parent().ok_or_else(backend_unavailable)?;
    for directory in [execution_root, parent] {
        File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(|_| backend_unavailable())?;
    }
    Ok(())
}

fn read_execution_owner(path: &Path) -> Result<DockerExecutionRootOwner, SandboxRuntimeError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| backend_unavailable())?;
    if !metadata.is_file()
        || is_link_or_reparse(&metadata)
        || metadata.len() == 0
        || metadata.len() > MAX_EXECUTION_OWNER_BYTES
    {
        return Err(backend_unavailable());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    open_regular_file_no_follow(path)
        .map_err(|_| backend_unavailable())?
        .take(MAX_EXECUTION_OWNER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| backend_unavailable())?;
    if bytes.len() as u64 != metadata.len() || bytes.len() as u64 > MAX_EXECUTION_OWNER_BYTES {
        return Err(backend_unavailable());
    }
    let owner: DockerExecutionRootOwner =
        serde_json::from_slice(&bytes).map_err(|_| backend_unavailable())?;
    if !valid_service_instance(&owner.service_instance) {
        return Err(backend_unavailable());
    }
    Ok(owner)
}

fn valid_service_instance(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(unix)]
    {
        false
    }
}

pub(crate) fn create_private_file(path: &Path) -> Result<File, SandboxRuntimeError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|_| backend_unavailable())
}

fn set_read_only(path: &Path) -> Result<(), SandboxRuntimeError> {
    let mut permissions = std::fs::metadata(path)
        .map_err(|_| backend_unavailable())?
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions).map_err(|_| backend_unavailable())
}

fn set_container_projection_permissions(
    root: &Path,
    executable_paths: &[PathBuf],
) -> Result<(), SandboxRuntimeError> {
    let executable_paths = executable_paths.iter().collect::<BTreeSet<_>>();
    let mut pending = vec![root.to_path_buf()];
    let mut directories = Vec::new();
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| backend_unavailable())?;
        if is_link_or_reparse(&metadata) {
            return Err(resource_changed());
        }
        if metadata.is_dir() {
            directories.push(path.clone());
            for child in std::fs::read_dir(&path).map_err(|_| backend_unavailable())? {
                pending.push(child.map_err(|_| backend_unavailable())?.path());
            }
        } else if metadata.is_file() {
            set_container_readable_file(&path, executable_paths.contains(&path))?;
        } else {
            return Err(resource_changed());
        }
    }
    #[cfg(unix)]
    for directory in directories.into_iter().rev() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o555))
            .map_err(|_| backend_unavailable())?;
    }
    #[cfg(windows)]
    let _ = directories;
    Ok(())
}

fn set_container_readable_file(path: &Path, executable: bool) -> Result<(), SandboxRuntimeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o555 } else { 0o444 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|_| backend_unavailable())
    }
    #[cfg(windows)]
    {
        let _ = executable;
        set_read_only(path)
    }
}

fn same_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    if left.len() != right.len() || left.modified().ok() != right.modified().ok() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino() && left.mode() == right.mode()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        left.creation_time() == right.creation_time()
            && left.file_attributes() == right.file_attributes()
            && left.file_size() == right.file_size()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenedFileIdentity(u64, u64);

fn opened_file_identity(file: &File) -> Result<OpenedFileIdentity, SandboxRuntimeError> {
    let (volume, file_id) =
        crate::filesystem_access::handles::file_identity(file).map_err(|_| resource_changed())?;
    Ok(OpenedFileIdentity(volume, file_id))
}

fn reject_hardlinks(metadata: &std::fs::Metadata, file: &File) -> Result<(), SandboxRuntimeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = file;
        if metadata.nlink() != 1 {
            return Err(resource_changed());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let _ = metadata;
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut information) }
            == 0
            || information.nNumberOfLinks != 1
        {
            return Err(resource_changed());
        }
    }
    Ok(())
}

pub(crate) fn discard_directory(path: &Path, expected_parent: &Path) {
    if path.is_absolute()
        && path.parent() == Some(expected_parent)
        && make_tree_removable(path).is_ok()
    {
        let _ = std::fs::remove_dir_all(path);
    }
}

fn make_tree_removable(root: &Path) -> Result<(), SandboxRuntimeError> {
    if !root.exists() {
        return Ok(());
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&path).map_err(|_| backend_unavailable())?;
        if is_link_or_reparse(&metadata) {
            return Err(backend_unavailable());
        }
        if metadata.is_dir() {
            set_owner_private(&path, true)?;
            for child in std::fs::read_dir(&path).map_err(|_| backend_unavailable())? {
                pending.push(child.map_err(|_| backend_unavailable())?.path());
            }
        } else if metadata.is_file() {
            set_owner_private(&path, false)?;
        } else {
            return Err(backend_unavailable());
        }
    }
    Ok(())
}

fn set_owner_private(path: &Path, directory: bool) -> Result<(), SandboxRuntimeError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if directory { 0o700 } else { 0o600 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|_| backend_unavailable())
    }
    #[cfg(windows)]
    {
        let _ = directory;
        let mut permissions = std::fs::metadata(path)
            .map_err(|_| backend_unavailable())?
            .permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(path, permissions).map_err(|_| backend_unavailable())
    }
}

fn hex_digest_bytes(digest: &SecurityDigest) -> Result<Vec<u8>, SandboxRuntimeError> {
    let hex = digest
        .as_str()
        .strip_prefix("sha256:")
        .ok_or_else(resource_changed)?;
    if hex.len() != 64 {
        return Err(resource_changed());
    }
    let mut bytes = Vec::with_capacity(32);
    for pair in hex.as_bytes().chunks_exact(2) {
        let text = std::str::from_utf8(pair).map_err(|_| resource_changed())?;
        bytes.push(u8::from_str_radix(text, 16).map_err(|_| resource_changed())?);
    }
    Ok(bytes)
}

fn security_digest(value: impl AsRef<[u8]>) -> Result<SecurityDigest, SandboxRuntimeError> {
    security_digest_bytes(Sha256::digest(value.as_ref()).as_slice())
}

fn security_digest_bytes(bytes: &[u8]) -> Result<SecurityDigest, SandboxRuntimeError> {
    SecurityDigest::parse(format!("sha256:{}", hex(bytes))).map_err(|_| resource_changed())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut result, "{byte:02x}");
    }
    result
}

fn backend_unavailable() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::BackendUnavailable)
}
fn filesystem_escape() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::FilesystemEscape)
}
fn resource_changed() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::ResourceIdentityChanged)
}
fn output_limit() -> SandboxRuntimeError {
    SandboxRuntimeError::from_code(SandboxErrorCode::OutputLimitExceeded)
}
