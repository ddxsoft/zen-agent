use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;
use zen_agent_domain::{
    ResourceBinding, ResourceIdentity, SandboxErrorCode, SandboxRuntimeError, SecurityDigest,
};

use super::error;

const RESOLVE_NO_XDEV: u64 = 0x01;
const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_NO_SYMLINKS: u64 = 0x04;
const RESOLVE_BENEATH: u64 = 0x08;
const SAFE_RESOLVE: u64 =
    RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS | RESOLVE_NO_XDEV;

pub(super) fn read_candidate_file(
    service_root: &Path,
    candidate: &Path,
    name: &str,
    max: u64,
) -> Result<Vec<u8>, SandboxRuntimeError> {
    let relative = candidate
        .join(name)
        .strip_prefix(service_root)
        .map_err(|_| escape())?
        .to_owned();
    let (parents, leaf) = components(relative.to_str().ok_or_else(escape)?)?;
    let parent = walk_directories(open_absolute_directory(service_root)?, &parents)?;
    let handle = openat2_component(
        parent.as_raw_fd(),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(handle.as_raw_fd())?;
    let mut file = File::from(handle);
    let mut bytes = Vec::new();
    (&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| changed())?;
    require_regular_single_link(file.as_raw_fd())?;
    if bytes.len() as u64 > max {
        return Err(error(SandboxErrorCode::OutputLimitExceeded));
    }
    Ok(bytes)
}

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

pub(super) fn canonical_plain_directory(path: &Path) -> Result<PathBuf, SandboxRuntimeError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| unavailable())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(escape());
    }
    let canonical = fs::canonicalize(path).map_err(|_| unavailable())?;
    let handle = open_absolute_directory(&canonical)?;
    require_directory(handle.as_raw_fd())?;
    Ok(canonical)
}

pub(super) fn capture_directory_binding(
    path: &Path,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    let canonical = canonical_plain_directory(path)?;
    let handle = open_absolute_directory(&canonical)?;
    let observed = statx_identity(handle.as_raw_fd())?;
    let identity = ResourceIdentity::linux(
        observed.mount_id,
        observed.device_major,
        observed.device_minor,
        observed.inode,
        None,
    )
    .map_err(|_| changed())?;
    ResourceBinding::new(canonical.to_string_lossy(), identity).map_err(|_| changed())
}

pub(super) fn capture_file_binding(
    workspace_root: &Path,
    relative_path: &str,
    max_bytes: u64,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    let workspace_root = canonical_plain_directory(workspace_root)?;
    let (parents, leaf) = components(relative_path)?;
    let parent = walk_directories(open_absolute_directory(&workspace_root)?, &parents)?;
    let handle = openat2_component(
        parent.as_raw_fd(),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(handle.as_raw_fd())?;
    let observed = statx_identity(handle.as_raw_fd())?;
    let digest = digest_open_file(File::from(handle), max_bytes)?;
    let identity = ResourceIdentity::linux(
        observed.mount_id,
        observed.device_major,
        observed.device_minor,
        observed.inode,
        Some(digest),
    )
    .map_err(|_| changed())?;
    ResourceBinding::new(
        workspace_root.join(relative_path).to_string_lossy(),
        identity,
    )
    .map_err(|_| changed())
}

pub(super) fn verify_descendant_directory(
    root: &Path,
    descendant: &Path,
) -> Result<(), SandboxRuntimeError> {
    let root = canonical_plain_directory(root)?;
    let relative = descendant.strip_prefix(&root).map_err(|_| escape())?;
    let mut current = open_absolute_directory(&root)?;
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(escape());
        };
        current = openat2_component(
            current.as_raw_fd(),
            name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )?;
        require_directory(current.as_raw_fd())?;
    }
    Ok(())
}

pub(super) fn create_no_replace(
    candidate_root: &Path,
    workspace_root: &Path,
    relative_path: &str,
    source_digest: &SecurityDigest,
    max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    let (parents, leaf) = components(relative_path)?;
    let source_parent = walk_directories(open_absolute_directory(candidate_root)?, &parents)?;
    let source = openat2_component(
        source_parent.as_raw_fd(),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(source.as_raw_fd())?;

    let workspace_root_handle = open_absolute_directory(workspace_root)?;
    let workspace_root_identity = statx_identity(workspace_root_handle.as_raw_fd())?;
    let target_parent = walk_directories(workspace_root_handle, &parents)?;
    let target_parent_identity = statx_identity(target_parent.as_raw_fd())?;
    let staging_name = format!(".zen-output-{}.tmp", Uuid::new_v4());
    let staging = openat2_component(
        target_parent.as_raw_fd(),
        OsStr::new(&staging_name),
        libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0o600,
    )?;
    let staging_identity = statx_identity(staging.as_raw_fd())?;

    let mut source_file = File::from(source);
    let mut staging_file = File::from(staging);
    let prepare_result = copy_and_verify(
        &mut source_file,
        &mut staging_file,
        source_digest,
        max_bytes,
    );
    if let Err(failure) = prepare_result {
        let _ = unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name));
        return Err(failure);
    }

    let rename_result = renameat2_no_replace(
        target_parent.as_raw_fd(),
        OsStr::new(&staging_name),
        target_parent.as_raw_fd(),
        leaf,
    );
    if let Err(failure) = rename_result {
        if unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name)).is_err() {
            return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
        }
        return Err(failure);
    }
    let (installed_identity, installed_digest) =
        named_file_observation(target_parent.as_raw_fd(), leaf, max_bytes)
            .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
    if !installed_identity.same_object(staging_identity) || &installed_digest != source_digest {
        return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
    }
    fsync_fd(target_parent.as_raw_fd())
        .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
    verify_parent_stable(
        workspace_root,
        &parents,
        workspace_root_identity,
        target_parent_identity,
    )
    .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
    Ok(())
}

pub(super) fn replace_exact(
    candidate_root: &Path,
    workspace_root: &Path,
    relative_path: &str,
    source_digest: &SecurityDigest,
    expected_target: &ResourceBinding,
    expected_target_digest: &SecurityDigest,
    max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    let (parents, leaf) = components(relative_path)?;
    let source_parent = walk_directories(open_absolute_directory(candidate_root)?, &parents)?;
    let source = openat2_component(
        source_parent.as_raw_fd(),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(source.as_raw_fd())?;
    let workspace_root_handle = open_absolute_directory(workspace_root)?;
    let workspace_root_identity = statx_identity(workspace_root_handle.as_raw_fd())?;
    let target_parent = walk_directories(workspace_root_handle, &parents)?;
    let target_parent_identity = statx_identity(target_parent.as_raw_fd())?;
    let target = openat2_component(
        target_parent.as_raw_fd(),
        leaf,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(target.as_raw_fd())?;
    let target_identity = statx_identity(target.as_raw_fd())?;
    let target_digest = digest_open_file(File::from(target), max_bytes)?;
    let target_binding = ResourceBinding::new(
        workspace_root.join(relative_path).to_string_lossy(),
        ResourceIdentity::linux(
            target_identity.mount_id,
            target_identity.device_major,
            target_identity.device_minor,
            target_identity.inode,
            Some(target_digest.clone()),
        )
        .map_err(|_| changed())?,
    )
    .map_err(|_| changed())?;
    if &target_binding != expected_target || &target_digest != expected_target_digest {
        return Err(error(SandboxErrorCode::OutputApplyConflict));
    }

    let staging_name = format!(".zen-output-{}.tmp", Uuid::new_v4());
    let staging = openat2_component(
        target_parent.as_raw_fd(),
        OsStr::new(&staging_name),
        libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0o600,
    )?;
    let staging_identity = statx_identity(staging.as_raw_fd())?;
    let mut source_file = File::from(source);
    let mut staging_file = File::from(staging);
    if let Err(failure) = copy_and_verify(
        &mut source_file,
        &mut staging_file,
        source_digest,
        max_bytes,
    ) {
        let _ = unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name));
        return Err(failure);
    }

    if renameat2_exchange(
        target_parent.as_raw_fd(),
        OsStr::new(&staging_name),
        target_parent.as_raw_fd(),
        leaf,
    )
    .is_err()
    {
        let cleanup = unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name));
        return Err(if cleanup.is_ok() {
            error(SandboxErrorCode::OutputApplyConflict)
        } else {
            error(SandboxErrorCode::OutputApplyAmbiguous)
        });
    }

    let installed = named_file_observation(target_parent.as_raw_fd(), leaf, max_bytes);
    let quarantined = named_file_observation(
        target_parent.as_raw_fd(),
        OsStr::new(&staging_name),
        max_bytes,
    );
    let (installed_identity, installed_digest, quarantined_identity, quarantined_digest) =
        match (installed, quarantined) {
            (
                Ok((installed_identity, installed_digest)),
                Ok((quarantined_identity, quarantined_digest)),
            ) => (
                installed_identity,
                installed_digest,
                quarantined_identity,
                quarantined_digest,
            ),
            _ => return Err(error(SandboxErrorCode::OutputApplyAmbiguous)),
        };
    if !installed_identity.same_object(staging_identity)
        || !quarantined_identity.same_object(target_identity)
    {
        return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
    }
    if installed_digest != *source_digest || quarantined_digest != *expected_target_digest {
        let installed_now = named_identity(target_parent.as_raw_fd(), leaf);
        let quarantined_now = named_identity(target_parent.as_raw_fd(), OsStr::new(&staging_name));
        if !installed_now.is_ok_and(|identity| identity.same_object(staging_identity))
            || !quarantined_now.is_ok_and(|identity| identity.same_object(target_identity))
            || renameat2_exchange(
                target_parent.as_raw_fd(),
                OsStr::new(&staging_name),
                target_parent.as_raw_fd(),
                leaf,
            )
            .is_err()
            || !named_identity(target_parent.as_raw_fd(), leaf)
                .is_ok_and(|identity| identity.same_object(target_identity))
            || !named_identity(target_parent.as_raw_fd(), OsStr::new(&staging_name))
                .is_ok_and(|identity| identity.same_object(staging_identity))
            || unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name)).is_err()
            || fsync_fd(target_parent.as_raw_fd()).is_err()
            || verify_parent_stable(
                workspace_root,
                &parents,
                workspace_root_identity,
                target_parent_identity,
            )
            .is_err()
        {
            return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
        }
        return Err(error(SandboxErrorCode::OutputApplyConflict));
    }
    if unlinkat_file(target_parent.as_raw_fd(), OsStr::new(&staging_name)).is_err()
        || fsync_fd(target_parent.as_raw_fd()).is_err()
    {
        return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
    }
    verify_parent_stable(
        workspace_root,
        &parents,
        workspace_root_identity,
        target_parent_identity,
    )
    .map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
    Ok(())
}

pub(super) fn discard_candidate(
    service_root: &Path,
    candidate_root: &Path,
) -> Result<(), SandboxRuntimeError> {
    verify_descendant_directory(service_root, candidate_root)?;
    let execution_root = candidate_root.parent().ok_or_else(escape)?;
    fs::remove_dir_all(execution_root).map_err(|_| unavailable())
}

fn components(path: &str) -> Result<(Vec<&OsStr>, &OsStr), SandboxRuntimeError> {
    let mut names = Vec::new();
    for component in Path::new(path).components() {
        let std::path::Component::Normal(name) = component else {
            return Err(escape());
        };
        names.push(name);
    }
    let leaf = names.pop().ok_or_else(escape)?;
    Ok((names, leaf))
}

fn walk_directories(
    mut current: OwnedFd,
    components: &[&OsStr],
) -> Result<OwnedFd, SandboxRuntimeError> {
    for component in components {
        current = openat2_component(
            current.as_raw_fd(),
            component,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )?;
        require_directory(current.as_raw_fd())?;
    }
    Ok(current)
}

fn verify_parent_stable(
    workspace_root: &Path,
    parents: &[&OsStr],
    expected_root: LinuxIdentity,
    expected_parent: LinuxIdentity,
) -> Result<(), SandboxRuntimeError> {
    let root = open_absolute_directory(workspace_root)?;
    if !statx_identity(root.as_raw_fd())?.same_object(expected_root) {
        return Err(changed());
    }
    let parent = walk_directories(root, parents)?;
    if !statx_identity(parent.as_raw_fd())?.same_object(expected_parent) {
        return Err(changed());
    }
    Ok(())
}

fn named_identity(parent: RawFd, name: &OsStr) -> Result<LinuxIdentity, SandboxRuntimeError> {
    let file = openat2_component(
        parent,
        name,
        libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(file.as_raw_fd())?;
    statx_identity(file.as_raw_fd())
}

fn named_file_observation(
    parent: RawFd,
    name: &OsStr,
    max_bytes: u64,
) -> Result<(LinuxIdentity, SecurityDigest), SandboxRuntimeError> {
    let file = openat2_component(
        parent,
        name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        0,
    )?;
    require_regular_single_link(file.as_raw_fd())?;
    let identity = statx_identity(file.as_raw_fd())?;
    let digest = digest_open_file(File::from(file), max_bytes)?;
    Ok((identity, digest))
}

fn open_absolute_directory(path: &Path) -> Result<OwnedFd, SandboxRuntimeError> {
    let name = c_string(path.as_os_str())?;
    let fd = unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    owned_fd(fd)
}

fn openat2_component(
    parent: RawFd,
    name: &OsStr,
    flags: i32,
    mode: u32,
) -> Result<OwnedFd, SandboxRuntimeError> {
    let name = c_string(name)?;
    let how = OpenHow {
        flags: flags as u64,
        mode: mode as u64,
        resolve: SAFE_RESOLVE,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            parent,
            name.as_ptr(),
            &how as *const OpenHow,
            std::mem::size_of::<OpenHow>(),
        ) as i32
    };
    owned_fd(fd)
}

fn renameat2_no_replace(
    old_parent: RawFd,
    old_name: &OsStr,
    new_parent: RawFd,
    new_name: &OsStr,
) -> Result<(), SandboxRuntimeError> {
    let old_name = c_string(old_name)?;
    let new_name = c_string(new_name)?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            old_parent,
            old_name.as_ptr(),
            new_parent,
            new_name.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
        Err(error(SandboxErrorCode::OutputApplyConflict))
    } else {
        Err(unavailable())
    }
}

fn renameat2_exchange(
    old_parent: RawFd,
    old_name: &OsStr,
    new_parent: RawFd,
    new_name: &OsStr,
) -> Result<(), SandboxRuntimeError> {
    let old_name = c_string(old_name)?;
    let new_name = c_string(new_name)?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            old_parent,
            old_name.as_ptr(),
            new_parent,
            new_name.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(unavailable())
    }
}

fn unlinkat_file(parent: RawFd, name: &OsStr) -> Result<(), SandboxRuntimeError> {
    let name = c_string(name)?;
    if unsafe { libc::unlinkat(parent, name.as_ptr(), 0) } == 0 {
        Ok(())
    } else {
        Err(unavailable())
    }
}

fn copy_and_verify(
    source: &mut File,
    staging: &mut File,
    expected_digest: &SecurityDigest,
    max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = source.read(&mut buffer).map_err(|_| changed())?;
        if count == 0 {
            break;
        }
        total = total.checked_add(count as u64).ok_or_else(changed)?;
        if total > max_bytes {
            return Err(error(SandboxErrorCode::OutputLimitExceeded));
        }
        hasher.update(&buffer[..count]);
        staging
            .write_all(&buffer[..count])
            .map_err(|_| unavailable())?;
    }
    let observed =
        SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).map_err(|_| changed())?;
    if &observed != expected_digest {
        return Err(changed());
    }
    staging.sync_all().map_err(|_| unavailable())
}

#[derive(Clone, Copy)]
struct LinuxIdentity {
    mount_id: u64,
    device_major: u32,
    device_minor: u32,
    inode: u64,
}

impl LinuxIdentity {
    fn same_object(self, other: Self) -> bool {
        self.mount_id == other.mount_id
            && self.device_major == other.device_major
            && self.device_minor == other.device_minor
            && self.inode == other.inode
    }
}

fn statx_identity(fd: RawFd) -> Result<LinuxIdentity, SandboxRuntimeError> {
    let empty = CString::new("").expect("empty CString");
    let mut info = unsafe { std::mem::zeroed::<libc::statx>() };
    let result = unsafe {
        libc::statx(
            fd,
            empty.as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
            libc::STATX_BASIC_STATS | libc::STATX_MNT_ID,
            &mut info,
        )
    };
    if result != 0
        || info.stx_mnt_id == 0
        || info.stx_ino == 0
        || info.stx_mask & libc::STATX_MNT_ID == 0
    {
        return Err(unavailable());
    }
    Ok(LinuxIdentity {
        mount_id: info.stx_mnt_id,
        device_major: info.stx_dev_major,
        device_minor: info.stx_dev_minor,
        inode: info.stx_ino,
    })
}

fn require_directory(fd: RawFd) -> Result<(), SandboxRuntimeError> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0 || stat.st_mode & libc::S_IFMT != libc::S_IFDIR {
        return Err(escape());
    }
    Ok(())
}

fn require_regular_single_link(fd: RawFd) -> Result<(), SandboxRuntimeError> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0
        || stat.st_mode & libc::S_IFMT != libc::S_IFREG
        || stat.st_nlink != 1
    {
        return Err(escape());
    }
    Ok(())
}

fn digest_open_file(mut file: File, max_bytes: u64) -> Result<SecurityDigest, SandboxRuntimeError> {
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|_| changed())?;
        if count == 0 {
            break;
        }
        total = total.checked_add(count as u64).ok_or_else(changed)?;
        if total > max_bytes {
            return Err(error(SandboxErrorCode::OutputLimitExceeded));
        }
        hasher.update(&buffer[..count]);
    }
    SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize())).map_err(|_| changed())
}

fn fsync_fd(fd: RawFd) -> Result<(), SandboxRuntimeError> {
    if unsafe { libc::fsync(fd) } == 0 {
        Ok(())
    } else {
        Err(unavailable())
    }
}

fn c_string(name: &OsStr) -> Result<CString, SandboxRuntimeError> {
    CString::new(name.as_bytes()).map_err(|_| escape())
}

fn owned_fd(fd: i32) -> Result<OwnedFd, SandboxRuntimeError> {
    if fd < 0 {
        Err(unavailable())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

fn unavailable() -> SandboxRuntimeError {
    error(SandboxErrorCode::BackendUnavailable)
}

fn changed() -> SandboxRuntimeError {
    error(SandboxErrorCode::ResourceIdentityChanged)
}

fn escape() -> SandboxRuntimeError {
    error(SandboxErrorCode::FilesystemEscape)
}
