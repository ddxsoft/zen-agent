//! Docker output approval requires a platform-specific file identity and
//! atomic, handle-relative mutations. Refuse construction before touching
//! the service root on hosts without those guarantees. Keep every operation
//! closed even if a future caller reaches it without constructing a broker.

use super::{unavailable, Path, PathBuf, ResourceBinding, SandboxRuntimeError, SecurityDigest};

pub(super) fn read_candidate_file(
    _service_root: &Path,
    _candidate: &Path,
    _name: &str,
    _max: u64,
) -> Result<Vec<u8>, SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn canonical_plain_directory(_path: &Path) -> Result<PathBuf, SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn capture_directory_binding(
    _path: &Path,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn capture_file_binding(
    _workspace_root: &Path,
    _relative_path: &str,
    _max_bytes: u64,
) -> Result<ResourceBinding, SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn verify_descendant_directory(
    _root: &Path,
    _descendant: &Path,
) -> Result<(), SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn create_no_replace(
    _candidate_root: &Path,
    _workspace_root: &Path,
    _relative_path: &str,
    _source_digest: &SecurityDigest,
    _max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn replace_exact(
    _candidate_root: &Path,
    _workspace_root: &Path,
    _relative_path: &str,
    _source_digest: &SecurityDigest,
    _expected_target: &ResourceBinding,
    _expected_target_digest: &SecurityDigest,
    _max_bytes: u64,
) -> Result<(), SandboxRuntimeError> {
    Err(unavailable())
}

pub(super) fn discard_candidate(
    _service_root: &Path,
    _candidate_root: &Path,
) -> Result<(), SandboxRuntimeError> {
    Err(unavailable())
}
