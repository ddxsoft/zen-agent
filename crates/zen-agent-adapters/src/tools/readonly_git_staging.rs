//! Service-owned staging for the fixed readonly Git workload. No Git engine or
//! subprocess runs on this path.
use super::readonly_git_snapshot::ReadonlyGitSnapshotLimits;
use crate::filesystem_access::handles::{file_identity, open_directory, PinnedWorkspace};
use crate::sandbox::docker::{control, snapshot, DockerServiceRootPolicy};
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zen_agent_domain::SecurityDigest;

pub const READONLY_GIT_EXECUTION_VIEW_BYTES: u64 = 288 * 1024 * 1024;
pub const READONLY_GIT_WORKLOAD_BYTES: u64 = 32 * 1024 * 1024;

pub struct ReadonlyGitPrivateDirectory {
    root: PathBuf,
    guard: Option<File>,
    authority: SecurityDigest,
    policy: DockerServiceRootPolicy,
}
impl ReadonlyGitPrivateDirectory {
    /// Startup only: the caller must hold the profile lock and have proved the
    /// original sandbox namespace quiescent, before admitting any new work.
    pub fn recover_abandoned_before_admission(parent: &Path) -> Result<usize> {
        let policy = snapshot::inspect_docker_service_root_policy(parent)?;
        ensure!(
            policy.allowed_write_principals.len() == 1
                && policy
                    .allowed_write_principals
                    .contains(&policy.service_identity),
            "git.staging.not_private"
        );
        #[cfg(unix)]
        ensure!(
            policy.service_identity == unsafe { libc::geteuid() }.to_string(),
            "git.staging.not_private"
        );
        control::verify_service_path_chain(&policy.root, &policy)?;
        let mut abandoned = Vec::new();
        for (index, entry) in std::fs::read_dir(&policy.root)?.enumerate() {
            ensure!(index < 4096, "git.staging.recovery_limit");
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name.strip_prefix("git-execution-") else {
                continue;
            };
            if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
                continue;
            }
            let root = entry.path();
            let authority = control::verify_service_path_chain(&root, &policy)?;
            let guard = open_directory(&root)?;
            // Reject links, hard links, oversized trees and authority drift
            // before removing any recovered directory.
            snapshot::digest_tree_bounded(&root, 16_384, READONLY_GIT_EXECUTION_VIEW_BYTES)?;
            abandoned.push((root, guard, authority));
        }
        let count = abandoned.len();
        for (root, guard, authority) in abandoned {
            Self {
                root,
                guard: Some(guard),
                authority,
                policy: policy.clone(),
            }
            .discard()?;
        }
        Ok(count)
    }
    pub fn create(parent: &Path) -> Result<Self> {
        let policy = snapshot::inspect_docker_service_root_policy(parent)?;
        ensure!(
            policy.allowed_write_principals.len() == 1
                && policy
                    .allowed_write_principals
                    .contains(&policy.service_identity),
            "git.staging.not_private"
        );
        #[cfg(unix)]
        ensure!(
            policy.service_identity == unsafe { libc::geteuid() }.to_string(),
            "git.staging.not_private"
        );
        control::verify_service_path_chain(&policy.root, &policy)?;
        let root = policy
            .root
            .join(format!("git-execution-{}", uuid::Uuid::new_v4()));
        snapshot::create_new_private_directory(&root)?;
        if let Err(error) = protect_private_root(&root, &policy.service_identity) {
            snapshot::discard_directory(&root, &policy.root);
            return Err(error);
        }
        let authority = control::verify_service_path_chain(&root, &policy)?;
        Ok(Self {
            guard: Some(open_directory(&root)?),
            root,
            authority,
            policy,
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn revalidate(&self) -> Result<()> {
        ensure!(
            file_identity(self.guard.as_ref().expect("held staging"))?
                == file_identity(&open_directory(&self.root)?)?
                && control::verify_service_path_chain(&self.root, &self.policy)? == self.authority,
            "git.staging.resource_changed"
        );
        Ok(())
    }
    pub fn create_directory(&self, name: &str) -> Result<PathBuf> {
        self.revalidate()?;
        ensure!(
            matches!(name, "workload" | "input"),
            "git.staging.path_invalid"
        );
        let path = self.root.join(name);
        snapshot::create_new_private_directory(&path)?;
        Ok(path)
    }
    /// Fixed document input in the same service-owned, pinned staging primitive.
    pub(crate) fn write_document_input(&self, bytes: &[u8]) -> Result<()> {
        self.revalidate()?;
        ensure!(bytes.len() <= 65_536, "document.input.budget_exceeded");
        let mut file = snapshot::create_private_file(&self.root.join("input/report.json"))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
    pub fn write_source_binding(&self, bytes: &[u8]) -> Result<PathBuf> {
        self.revalidate()?;
        ensure!(bytes.len() <= 16 * 1024, "git.staging.budget_exceeded");
        let path = self.root.join("source-binding.json");
        let mut file = snapshot::create_private_file(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(path)
    }
    pub fn digest(&self) -> Result<SecurityDigest> {
        self.revalidate()?;
        Ok(snapshot::digest_tree_bounded(
            &self.root,
            ReadonlyGitSnapshotLimits::default().max_entries,
            READONLY_GIT_EXECUTION_VIEW_BYTES,
        )?
        .0)
    }
    pub fn discard(mut self) -> Result<()> {
        self.revalidate()?;
        self.guard.take();
        snapshot::discard_directory(&self.root, &self.policy.root);
        ensure!(!self.root.exists(), "git.staging.cleanup_failed");
        Ok(())
    }
}

#[cfg(unix)]
fn protect_private_root(_root: &Path, _owner: &str) -> Result<()> {
    // Creation already uses mode 0700 and the caller pins the service UID.
    Ok(())
}

#[cfg(windows)]
fn protect_private_root(root: &Path, owner: &str) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};
    // This newly created directory becomes a nested service root. Its DACL
    // must be protected, as well as restricted to the already verified owner.
    let sddl: Vec<u16> = format!("D:P(A;OICI;FA;;;{owner})")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut descriptor = std::ptr::null_mut();
    ensure!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } != 0,
        "git.staging.authority_unavailable"
    );
    let path: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    let success = unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) };
    unsafe { LocalFree(descriptor) };
    ensure!(success != 0, "git.staging.authority_unavailable");
    Ok(())
}
impl Drop for ReadonlyGitPrivateDirectory {
    fn drop(&mut self) {
        let owned = self.guard.is_some() && self.revalidate().is_ok();
        self.guard.take();
        if owned {
            snapshot::discard_directory(&self.root, &self.policy.root);
        }
    }
}

/// Pin and copy exactly the two fixed bundle files. The caller subsequently
/// validates this bounded private copy with the existing static ABI loader.
pub fn copy_readonly_git_workload(
    source: &Path,
    destination: &Path,
    expected: &SecurityDigest,
) -> Result<SecurityDigest> {
    let pin = PinnedWorkspace::open(source)?;
    let mut manifest_digest = None;
    for (name, limit) in [
        ("manifest.json", 65_536),
        ("zen-agent-git-query", READONLY_GIT_WORKLOAD_BYTES - 65_536),
    ] {
        let mut source_file = pin.open_regular(pin.root(), Path::new(name))?;
        let size = source_file.observation().size;
        ensure!(size > 0 && size <= limit, "git.workload.budget_exceeded");
        let mut bytes = Vec::new();
        source_file
            .file_mut()
            .take(size + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size, "git.workload.resource_changed");
        source_file.verify_unchanged()?;
        let digest = SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(&bytes)))?;
        if name == "zen-agent-git-query" {
            ensure!(&digest == expected, "git.workload.resource_changed");
        } else {
            manifest_digest = Some(digest);
        }
        let mut output = snapshot::create_private_file(&destination.join(name))?;
        output.write_all(&bytes)?;
        output.sync_all()?;
    }
    Ok(manifest_digest.expect("fixed manifest"))
}
