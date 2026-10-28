use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileAttributeTagInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_RENAME_INFO, FILE_RENAME_INFO_0, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use zen_agent_domain::{
    ResourceBinding, ResourceIdentity, SandboxErrorCode, SandboxRuntimeError, SecurityDigest,
};

use super::error;

const SYNCHRONIZE: u32 = 0x0010_0000;
const OBJ_CASE_INSENSITIVE: u32 = 0x40;
const FILE_OPEN: u32 = 1;
const FILE_CREATE: u32 = 2;
const FILE_DIRECTORY_FILE: u32 = 0x1;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
const FILE_OPEN_REPARSE_POINT_NT: u32 = 0x0020_0000;
const FILE_RENAME_INFORMATION_CLASS: u32 = 10;
const FILE_DISPOSITION_INFORMATION_CLASS: u32 = 13;
const STATUS_OBJECT_NAME_COLLISION: i32 = 0xc000_0035_u32 as i32;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: HANDLE,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

#[repr(C)]
struct IoStatusBlock {
    status_or_pointer: usize,
    information: usize,
}

#[repr(C)]
struct FileDispositionInformation {
    delete_file: u8,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        file_handle: *mut HANDLE,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
        io_status_block: *mut IoStatusBlock,
        allocation_size: *mut i64,
        file_attributes: u32,
        share_access: u32,
        create_disposition: u32,
        create_options: u32,
        ea_buffer: *mut c_void,
        ea_length: u32,
    ) -> i32;

    fn NtSetInformationFile(
        file_handle: HANDLE,
        io_status_block: *mut IoStatusBlock,
        file_information: *mut c_void,
        length: u32,
        file_information_class: u32,
    ) -> i32;
}

struct OwnedHandle(HANDLE);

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
    let root = open_absolute_directory_with_access_and_share(
        service_root,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    let parent = walk_directories_with_access_and_share(
        root,
        &parents,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    let handle = nt_open_relative_with_share(
        parent.0,
        leaf,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    require_no_reparse(handle.0)?;
    require_regular_single_link(handle.0)?;
    let mut file = unsafe { File::from_raw_handle(handle.0 as _) };
    std::mem::forget(handle);
    let mut bytes = Vec::new();
    (&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| changed())?;
    if bytes.len() as u64 > max {
        return Err(error(SandboxErrorCode::OutputLimitExceeded));
    }
    Ok(bytes)
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) fn canonical_plain_directory(path: &Path) -> Result<PathBuf, SandboxRuntimeError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| unavailable())?;
    if !metadata.is_dir()
        || metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(unavailable());
    }
    let canonical = fs::canonicalize(path).map_err(|_| unavailable())?;
    let handle = open_absolute_directory(&canonical)?;
    require_no_reparse(handle.0)?;
    Ok(canonical)
}

pub(super) fn capture_directory_binding(
    path: &Path,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    let canonical = canonical_plain_directory(path)?;
    let handle = open_absolute_directory(&canonical)?;
    let (volume, file) = file_identity(handle.0)?;
    let identity = ResourceIdentity::windows(volume, format!("{file:032x}"), None, None)
        .map_err(|_| changed())?;
    let display = normalized_display(&canonical)?;
    ResourceBinding::new(display, identity).map_err(|_| changed())
}

pub(super) fn capture_file_binding(
    workspace_root: &Path,
    relative_path: &str,
    max_bytes: u64,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    let workspace_root = canonical_plain_directory(workspace_root)?;
    let (parents, leaf) = components(relative_path)?;
    let parent = walk_directories(open_absolute_directory(&workspace_root)?, &parents)?;
    let handle = nt_open_relative(
        parent.0,
        leaf,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | SYNCHRONIZE,
    )?;
    require_no_reparse(handle.0)?;
    require_regular_single_link(handle.0)?;
    let (volume, file_id) = file_identity(handle.0)?;
    let file = unsafe { File::from_raw_handle(handle.0 as _) };
    std::mem::forget(handle);
    let digest = digest_open_file(file, max_bytes)?;
    let identity = ResourceIdentity::windows(volume, format!("{file_id:032x}"), None, Some(digest))
        .map_err(|_| changed())?;
    let path = workspace_root.join(relative_path);
    ResourceBinding::new(normalized_display(&path)?, identity).map_err(|_| changed())
}

fn normalized_display(path: &Path) -> Result<String, SandboxRuntimeError> {
    let rendered = path.to_string_lossy();
    let display = rendered
        .strip_prefix(r"\\?\")
        .filter(|path| {
            path.len() >= 3
                && path.as_bytes()[0].is_ascii_alphabetic()
                && path.as_bytes()[1] == b':'
                && matches!(path.as_bytes()[2], b'\\' | b'/')
        })
        .unwrap_or(rendered.as_ref())
        .replace('\\', "/");
    let display = if display.len() >= 3 && display.as_bytes()[1] == b':' {
        let mut bytes = display.into_bytes();
        bytes[0] = bytes[0].to_ascii_uppercase();
        String::from_utf8(bytes).map_err(|_| changed())?
    } else {
        display
    };
    Ok(display)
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
        current = nt_open_relative(
            current.0,
            name,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT,
            GENERIC_READ | SYNCHRONIZE,
        )?;
        require_no_reparse(current.0)?;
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
    let candidate_root_handle = open_absolute_directory_with_access_and_share(
        candidate_root,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    let source_parent = walk_directories_with_access_and_share(
        candidate_root_handle,
        &parents,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    let source = nt_open_relative_with_share(
        source_parent.0,
        leaf,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
    )?;
    require_no_reparse(source.0)?;
    require_regular_single_link(source.0)?;
    let workspace_root_handle = open_absolute_directory_with_access_and_share(
        workspace_root,
        GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let target_parent = walk_directories_with_access_and_share(
        workspace_root_handle,
        &parents,
        GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let staging_name = format!(".zen-output-{}.tmp", Uuid::new_v4());
    let staging = nt_open_relative(
        target_parent.0,
        staging_name.as_ref(),
        FILE_CREATE,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | GENERIC_WRITE | DELETE | SYNCHRONIZE,
    )?;
    require_no_reparse(staging.0)?;

    let mut source_file = unsafe { File::from_raw_handle(source.0 as _) };
    std::mem::forget(source);
    let mut staging_file = unsafe { File::from_raw_handle(staging.0 as _) };
    std::mem::forget(staging);
    let prepare_result = (|| {
        let mut hasher = Sha256::new();
        let mut total = 0_u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = source_file.read(&mut buffer).map_err(|_| changed())?;
            if count == 0 {
                break;
            }
            total = total.checked_add(count as u64).ok_or_else(changed)?;
            if total > max_bytes {
                return Err(error(SandboxErrorCode::OutputLimitExceeded));
            }
            hasher.update(&buffer[..count]);
            staging_file
                .write_all(&buffer[..count])
                .map_err(|_| unavailable())?;
        }
        let observed = SecurityDigest::parse(format!("sha256:{:x}", hasher.finalize()))
            .map_err(|_| changed())?;
        if &observed != source_digest {
            return Err(SandboxRuntimeError::new(
                SandboxErrorCode::ResourceIdentityChanged,
                "candidate source digest changed",
            )
            .unwrap_or_else(|error| error));
        }
        staging_file.sync_all().map_err(|_| unavailable())
    })();
    if let Err(failure) = prepare_result {
        let _ = mark_delete_on_close(staging_file.as_raw_handle() as HANDLE);
        return Err(failure);
    }
    if let Err(status) = rename_handle_no_replace(
        staging_file.as_raw_handle() as HANDLE,
        target_parent.0,
        leaf,
    ) {
        if mark_delete_on_close(staging_file.as_raw_handle() as HANDLE).is_err() {
            return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
        }
        return Err(if status == STATUS_OBJECT_NAME_COLLISION {
            error(SandboxErrorCode::OutputApplyConflict)
        } else {
            SandboxRuntimeError::new(
                SandboxErrorCode::OutputApplyConflict,
                format!("handle-relative no-replace failed with NTSTATUS 0x{status:08x}"),
            )
            .unwrap_or_else(|error| error)
        });
    }
    sync_directory(target_parent.0).map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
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
    let source_parent = walk_directories_with_access_and_share(
        open_absolute_directory_with_access_and_share(
            candidate_root,
            GENERIC_READ | SYNCHRONIZE,
            FILE_SHARE_READ,
        )?,
        &parents,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ,
    )?;
    let source = nt_open_relative_with_share(
        source_parent.0,
        leaf,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
    )?;
    require_no_reparse(source.0)?;
    require_regular_single_link(source.0)?;

    let workspace_root_handle = open_absolute_directory_with_access_and_share(
        workspace_root,
        GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let target_parent = walk_directories_with_access_and_share(
        workspace_root_handle,
        &parents,
        GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    let target = nt_open_relative_with_share(
        target_parent.0,
        leaf,
        FILE_OPEN,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | DELETE | SYNCHRONIZE,
        FILE_SHARE_READ | FILE_SHARE_DELETE,
    )?;
    require_no_reparse(target.0)?;
    require_regular_single_link(target.0)?;
    let (target_volume, target_file_id) = file_identity(target.0)?;
    let mut target_file = unsafe { File::from_raw_handle(target.0 as _) };
    std::mem::forget(target);
    let observed_target_digest = digest_open_file_ref(&mut target_file, max_bytes)?;
    let observed_target_identity = ResourceIdentity::windows(
        target_volume,
        format!("{target_file_id:032x}"),
        None,
        Some(observed_target_digest.clone()),
    )
    .map_err(|_| changed())?;
    let observed_target = ResourceBinding::new(
        normalized_display(&workspace_root.join(relative_path))?,
        observed_target_identity,
    )
    .map_err(|_| changed())?;
    if &observed_target != expected_target || &observed_target_digest != expected_target_digest {
        return Err(error(SandboxErrorCode::OutputApplyConflict));
    }

    let staging_name = format!(".zen-output-{}.tmp", Uuid::new_v4());
    let staging = nt_open_relative(
        target_parent.0,
        staging_name.as_ref(),
        FILE_CREATE,
        FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT | FILE_SYNCHRONOUS_IO_NONALERT,
        GENERIC_READ | GENERIC_WRITE | DELETE | SYNCHRONIZE,
    )?;
    require_no_reparse(staging.0)?;
    let mut source_file = unsafe { File::from_raw_handle(source.0 as _) };
    std::mem::forget(source);
    let mut staging_file = unsafe { File::from_raw_handle(staging.0 as _) };
    std::mem::forget(staging);
    if let Err(failure) = copy_and_verify(
        &mut source_file,
        &mut staging_file,
        source_digest,
        max_bytes,
    ) {
        let _ = mark_delete_on_close(staging_file.as_raw_handle() as HANDLE);
        return Err(failure);
    }

    use std::io::{Seek, SeekFrom};
    target_file
        .seek(SeekFrom::Start(0))
        .map_err(|_| changed())?;
    if digest_open_file_ref(&mut target_file, max_bytes)? != *expected_target_digest
        || file_identity(target_file.as_raw_handle() as HANDLE)? != (target_volume, target_file_id)
    {
        let _ = mark_delete_on_close(staging_file.as_raw_handle() as HANDLE);
        return Err(error(SandboxErrorCode::OutputApplyConflict));
    }

    let quarantine_name = format!(".zen-quarantine-{}.tmp", Uuid::new_v4());
    if rename_handle_no_replace(
        target_file.as_raw_handle() as HANDLE,
        target_parent.0,
        quarantine_name.as_ref(),
    )
    .is_err()
    {
        let cleanup = mark_delete_on_close(staging_file.as_raw_handle() as HANDLE);
        return Err(if cleanup.is_ok() {
            error(SandboxErrorCode::OutputApplyConflict)
        } else {
            error(SandboxErrorCode::OutputApplyAmbiguous)
        });
    }
    if sync_directory(target_parent.0).is_err() {
        return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
    }

    if rename_handle_no_replace(
        staging_file.as_raw_handle() as HANDLE,
        target_parent.0,
        leaf,
    )
    .is_err()
    {
        let restored =
            rename_handle_no_replace(target_file.as_raw_handle() as HANDLE, target_parent.0, leaf)
                .and_then(|_| sync_directory(target_parent.0).map_err(|_| -1));
        let staging_clean = mark_delete_on_close(staging_file.as_raw_handle() as HANDLE);
        return Err(if restored.is_ok() && staging_clean.is_ok() {
            error(SandboxErrorCode::OutputApplyConflict)
        } else {
            error(SandboxErrorCode::OutputApplyAmbiguous)
        });
    }
    if sync_directory(target_parent.0).is_err()
        || mark_delete_on_close(target_file.as_raw_handle() as HANDLE).is_err()
    {
        return Err(error(SandboxErrorCode::OutputApplyAmbiguous));
    }
    drop(target_file);
    sync_directory(target_parent.0).map_err(|_| error(SandboxErrorCode::OutputApplyAmbiguous))?;
    Ok(())
}

pub(super) fn discard_candidate(
    service_root: &Path,
    candidate_root: &Path,
) -> Result<(), SandboxRuntimeError> {
    verify_descendant_directory(service_root, candidate_root)?;
    let execution_root = candidate_root.parent().ok_or_else(escape)?;
    fs::remove_dir_all(execution_root).map_err(|_| unavailable())?;
    Ok(())
}

fn components(
    path: &str,
) -> Result<(Vec<&std::ffi::OsStr>, &std::ffi::OsStr), SandboxRuntimeError> {
    let values = Path::new(path).components().collect::<Vec<_>>();
    let mut names = Vec::with_capacity(values.len());
    for component in values {
        let std::path::Component::Normal(name) = component else {
            return Err(escape());
        };
        names.push(name);
    }
    let leaf = names.pop().ok_or_else(escape)?;
    Ok((names, leaf))
}

fn walk_directories(
    current: OwnedHandle,
    components: &[&std::ffi::OsStr],
) -> Result<OwnedHandle, SandboxRuntimeError> {
    walk_directories_with_access(current, components, GENERIC_READ | SYNCHRONIZE)
}

fn walk_directories_with_access(
    current: OwnedHandle,
    components: &[&std::ffi::OsStr],
    access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    walk_directories_with_access_and_share(
        current,
        components,
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
}

fn walk_directories_with_access_and_share(
    mut current: OwnedHandle,
    components: &[&std::ffi::OsStr],
    access: u32,
    share_access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    for component in components {
        current = nt_open_relative_with_share(
            current.0,
            component,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT_NT,
            access,
            share_access,
        )?;
        require_no_reparse(current.0)?;
    }
    Ok(current)
}

fn open_absolute_directory(path: &Path) -> Result<OwnedHandle, SandboxRuntimeError> {
    open_absolute_directory_with_access(path, GENERIC_READ | SYNCHRONIZE)
}

fn open_absolute_directory_with_access(
    path: &Path,
    access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    open_absolute_directory_with_access_and_share(
        path,
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
}

fn open_absolute_directory_with_access_and_share(
    path: &Path,
    access: u32,
    share_access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            share_access,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        Err(unavailable())
    } else {
        Ok(OwnedHandle(handle))
    }
}

fn nt_open_relative(
    parent: HANDLE,
    name: &std::ffi::OsStr,
    disposition: u32,
    options: u32,
    access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    nt_open_relative_with_share(
        parent,
        name,
        disposition,
        options,
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
}

fn nt_open_relative_with_share(
    parent: HANDLE,
    name: &std::ffi::OsStr,
    disposition: u32,
    options: u32,
    access: u32,
    share_access: u32,
) -> Result<OwnedHandle, SandboxRuntimeError> {
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    let byte_len = wide.len().checked_mul(2).ok_or_else(unavailable)?;
    let length = u16::try_from(byte_len).map_err(|_| unavailable())?;
    let mut unicode = UnicodeString {
        length,
        maximum_length: length,
        buffer: wide.as_mut_ptr(),
    };
    let mut attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root_directory: parent,
        object_name: &mut unicode,
        attributes: OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    let mut status = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let mut handle = INVALID_HANDLE_VALUE;
    let ntstatus = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &mut attributes,
            &mut status,
            std::ptr::null_mut(),
            FILE_ATTRIBUTE_NORMAL,
            share_access,
            disposition,
            options,
            std::ptr::null_mut(),
            0,
        )
    };
    if ntstatus < 0 || handle == INVALID_HANDLE_VALUE {
        Err(unavailable())
    } else {
        Ok(OwnedHandle(handle))
    }
}

fn require_no_reparse(handle: HANDLE) -> Result<(), SandboxRuntimeError> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
        || info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.ReparseTag != 0
    {
        return Err(escape());
    }
    Ok(())
}

fn file_identity(handle: HANDLE) -> Result<(u32, u64), SandboxRuntimeError> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(unavailable());
    }
    Ok((
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

fn require_regular_single_link(handle: HANDLE) -> Result<(), SandboxRuntimeError> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(unavailable());
    }
    if info.dwFileAttributes & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY
        != 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.nNumberOfLinks != 1
    {
        return Err(escape());
    }
    Ok(())
}

fn digest_open_file(mut file: File, max_bytes: u64) -> Result<SecurityDigest, SandboxRuntimeError> {
    digest_open_file_ref(&mut file, max_bytes)
}

fn digest_open_file_ref(
    file: &mut File,
    max_bytes: u64,
) -> Result<SecurityDigest, SandboxRuntimeError> {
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

fn rename_handle_no_replace(
    source: HANDLE,
    target_parent: HANDLE,
    target_name: &std::ffi::OsStr,
) -> Result<(), i32> {
    let wide = target_name.encode_wide().collect::<Vec<_>>();
    let name_bytes = wide
        .len()
        .checked_mul(2)
        .ok_or(STATUS_OBJECT_NAME_COLLISION)?;
    let offset = offset_of!(FILE_RENAME_INFO, FileName);
    let mut buffer = vec![
        0_u8;
        size_of::<FILE_RENAME_INFO>()
            .checked_add(name_bytes)
            .ok_or(STATUS_OBJECT_NAME_COLLISION)?
    ];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous = FILE_RENAME_INFO_0 {
            ReplaceIfExists: false,
        };
        (*info).RootDirectory = target_parent;
        (*info).FileNameLength =
            u32::try_from(name_bytes).map_err(|_| STATUS_OBJECT_NAME_COLLISION)?;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            buffer.as_mut_ptr().add(offset).cast::<u16>(),
            wide.len(),
        );
    }
    let mut io_status = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtSetInformationFile(
            source,
            &mut io_status,
            buffer.as_mut_ptr().cast(),
            u32::try_from(buffer.len()).map_err(|_| STATUS_OBJECT_NAME_COLLISION)?,
            FILE_RENAME_INFORMATION_CLASS,
        )
    };
    if status < 0 {
        return Err(status);
    }
    Ok(())
}

fn mark_delete_on_close(handle: HANDLE) -> Result<(), SandboxRuntimeError> {
    let mut disposition = FileDispositionInformation { delete_file: 1 };
    let mut io_status = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtSetInformationFile(
            handle,
            &mut io_status,
            (&mut disposition as *mut FileDispositionInformation).cast(),
            size_of::<FileDispositionInformation>() as u32,
            FILE_DISPOSITION_INFORMATION_CLASS,
        )
    };
    if status < 0 {
        Err(unavailable())
    } else {
        Ok(())
    }
}

fn sync_directory(handle: HANDLE) -> Result<(), SandboxRuntimeError> {
    use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;
    if unsafe { FlushFileBuffers(handle) } == 0 {
        return Err(SandboxRuntimeError::new(
            SandboxErrorCode::BackendUnavailable,
            format!("parent sync failed: {}", std::io::Error::last_os_error()),
        )
        .unwrap_or_else(|error| error));
    }
    Ok(())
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

use std::os::windows::fs::MetadataExt;
use std::os::windows::io::AsRawHandle;
