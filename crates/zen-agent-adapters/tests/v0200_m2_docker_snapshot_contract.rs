use std::io::Cursor;

use sha2::{Digest, Sha256};
use zen_agent_adapters::{
    inspect_docker_service_root_policy, DockerOutputLimits, DockerServiceRootPolicy,
    DockerSnapshotRequest, DockerSnapshotStore,
};
use zen_agent_domain::{
    BackendGeneration, ExecutionIdentity, PreparedResourceBinding, ResourceBinding,
    ResourceIdentity, SandboxErrorCode, SecurityDigest,
};

fn digest(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn policy(root: &std::path::Path) -> DockerServiceRootPolicy {
    #[cfg(windows)]
    protect_fixture_dacl(root);
    inspect_docker_service_root_policy(root).unwrap()
}

/// The production policy intentionally rejects inherited DACLs. Temp directories inherit one,
/// so Windows tests must create the same explicit protected service-root boundary they model.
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
    let wide_path = root
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_ne!(
        unsafe { SetFileSecurityW(wide_path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
        0
    );
    unsafe { LocalFree(descriptor.cast()) };
}

fn display_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn startup_reconcile_discovers_only_exact_owned_execution_roots() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("tool.txt"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let binding = ResourceBinding::new(
        display_path(&source.path().join("tool.txt")),
        ResourceIdentity::snapshot(digest(b"abc")).unwrap(),
    )
    .unwrap();
    let owned = ExecutionIdentity::new();
    let foreign = ExecutionIdentity::new();
    store
        .seal_owned(
            &owned,
            source.path(),
            &[DockerSnapshotRequest::new(binding.clone(), 3, 1).unwrap()],
            3,
            "service-a",
            BackendGeneration::new(7).unwrap(),
        )
        .unwrap();
    store
        .seal_owned(
            &foreign,
            source.path(),
            &[DockerSnapshotRequest::new(binding, 3, 1).unwrap()],
            3,
            "service-b",
            BackendGeneration::new(7).unwrap(),
        )
        .unwrap();

    assert_eq!(
        store
            .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
            .unwrap(),
        std::collections::BTreeSet::from([owned])
    );
}

#[test]
fn startup_reconcile_fails_closed_on_same_service_stale_generation_root() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("tool.txt"), b"abc").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let binding = ResourceBinding::new(
        display_path(&source.path().join("tool.txt")),
        ResourceIdentity::snapshot(digest(b"abc")).unwrap(),
    )
    .unwrap();
    store
        .seal_owned(
            &ExecutionIdentity::new(),
            source.path(),
            &[DockerSnapshotRequest::new(binding, 3, 1).unwrap()],
            3,
            "service-a",
            BackendGeneration::new(6).unwrap(),
        )
        .unwrap();

    assert!(store
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .is_err());
}

#[test]
fn startup_reconcile_rejects_unmarked_and_unbounded_execution_roots() {
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let docker_root = service.path().join("sandbox").join("docker");
    std::fs::create_dir_all(&docker_root).unwrap();
    std::fs::create_dir(docker_root.join(ExecutionIdentity::new().to_string())).unwrap();
    assert!(store
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .is_err());

    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let execution_root = service
        .path()
        .join("sandbox")
        .join("docker")
        .join(ExecutionIdentity::new().to_string());
    std::fs::create_dir_all(&execution_root).unwrap();
    std::fs::write(
        execution_root.join(".zen-agent-execution-owner-v1.json"),
        b"{not-json}",
    )
    .unwrap();
    assert!(store
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .is_err());

    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let docker_root = service.path().join("sandbox").join("docker");
    std::fs::create_dir_all(&docker_root).unwrap();
    for index in 0..=4096 {
        std::fs::create_dir(docker_root.join(format!("entry-{index:04}"))).unwrap();
    }
    assert!(store
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .is_err());
}

#[test]
fn seals_regular_inputs_and_empty_directories_without_writable_source_mounts() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("tool.txt"), b"abc").unwrap();
    std::fs::create_dir(source.path().join("empty")).unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let approved = ResourceBinding::new(
        display_path(&source.path().join("tool.txt")),
        ResourceIdentity::snapshot(digest(b"abc")).unwrap(),
    )
    .unwrap();
    let empty = ResourceBinding::new(
        display_path(&source.path().join("empty")),
        ResourceIdentity::snapshot(
            SecurityDigest::parse(
                "sha256:0433410ae6e01470ec89535126521633a9d510f5e1709e12a394fcddbd2cabfe",
            )
            .unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    let execution = ExecutionIdentity::new();
    let sealed = store
        .seal(
            &execution,
            source.path(),
            &[
                DockerSnapshotRequest::new(approved.clone(), 3, 1).unwrap(),
                DockerSnapshotRequest::new(empty.clone(), 1, 1).unwrap(),
            ],
            3,
        )
        .unwrap();

    assert_eq!(sealed.bindings().len(), 2);
    let binding: &PreparedResourceBinding = &sealed.bindings()[0];
    assert_eq!(binding.approved(), &approved);
    assert!(binding.handle_token().starts_with("docker-snapshot:v1:"));
    assert_eq!(
        std::fs::read(sealed.root().join("tool.txt")).unwrap(),
        b"abc"
    );
    assert!(sealed.root().join("empty").is_dir());
    assert!(sealed
        .control_mounts()
        .iter()
        .all(|mount| mount.read_only()));
    assert_eq!(sealed.control_mounts().len(), 3);
    sealed.revalidate().unwrap();
    let control = sealed.control_mounts()[0].host_path();
    let mut permissions = std::fs::metadata(control).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(windows)]
    {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
    }
    std::fs::set_permissions(control, permissions).unwrap();
    std::fs::write(control, b"changed").unwrap();
    assert!(sealed.revalidate().is_err());
}

#[test]
fn seals_overlapping_plan_bindings_from_one_authorization_root_snapshot() {
    let source = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("src")).unwrap();
    std::fs::write(source.path().join("src").join("tool"), b"abc").unwrap();
    let root_digest = directory_digest(source.path());
    let src_digest = directory_digest(&source.path().join("src"));
    let bindings = vec![
        ResourceBinding::new(
            display_path(source.path()),
            ResourceIdentity::snapshot(root_digest).unwrap(),
        )
        .unwrap(),
        ResourceBinding::new(
            display_path(&source.path().join("src")),
            ResourceIdentity::snapshot(src_digest).unwrap(),
        )
        .unwrap(),
        ResourceBinding::new(
            display_path(&source.path().join("src").join("tool")),
            ResourceIdentity::snapshot(digest(b"abc")).unwrap(),
        )
        .unwrap(),
    ];
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let sealed = store
        .seal_plan_bindings_owned(
            &ExecutionIdentity::new(),
            &bindings[0],
            &bindings,
            3,
            "service-a",
            BackendGeneration::new(7).unwrap(),
        )
        .unwrap();

    assert_eq!(sealed.bindings().len(), bindings.len());
    assert_eq!(
        std::fs::read(sealed.root().join("src").join("tool")).unwrap(),
        b"abc"
    );
    for approved in &bindings {
        assert!(sealed
            .bindings()
            .iter()
            .any(|prepared| prepared.approved() == approved));
    }
    sealed.revalidate().unwrap();
}

#[test]
fn failed_owned_plan_seal_removes_the_execution_root_before_returning() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("tool.txt"), b"actual").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let execution = ExecutionIdentity::new();
    let stale_root = ResourceBinding::new(
        display_path(source.path()),
        ResourceIdentity::snapshot(digest(b"stale")).unwrap(),
    )
    .unwrap();

    assert!(store
        .seal_plan_bindings_owned(
            &execution,
            &stale_root,
            std::slice::from_ref(&stale_root),
            64,
            "service-a",
            BackendGeneration::new(7).unwrap(),
        )
        .is_err());
    assert!(
        !service
            .path()
            .join("sandbox")
            .join("docker")
            .join(execution.to_string())
            .exists(),
        "failed preparation must leave no service-owned execution root"
    );
    assert!(store
        .discover_owned_execution_roots("service-a", BackendGeneration::new(7).unwrap())
        .unwrap()
        .is_empty());
}

#[test]
fn existing_execution_root_is_not_reused_or_deleted_by_a_new_seal() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("tool.txt"), b"actual").unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let execution = ExecutionIdentity::new();
    let execution_root = service
        .path()
        .join("sandbox")
        .join("docker")
        .join(execution.to_string());
    std::fs::create_dir_all(&execution_root).unwrap();
    std::fs::write(execution_root.join("existing-artifact"), b"keep").unwrap();
    let root = ResourceBinding::new(
        display_path(source.path()),
        ResourceIdentity::snapshot(directory_digest(source.path())).unwrap(),
    )
    .unwrap();

    let error = store
        .seal_plan_bindings_owned(
            &execution,
            &root,
            std::slice::from_ref(&root),
            64,
            "service-a",
            BackendGeneration::new(7).unwrap(),
        )
        .err()
        .unwrap();

    assert_eq!(error.code(), SandboxErrorCode::ReconcileFailed);
    assert_eq!(
        std::fs::read(execution_root.join("existing-artifact")).unwrap(),
        b"keep"
    );
}

#[test]
fn rejects_links_traversal_collisions_and_exact_limit_overflow() {
    let source = tempfile::tempdir().unwrap();
    std::fs::write(source.path().join("a.txt"), b"abcd").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 4).unwrap();
    let execution = ExecutionIdentity::new();

    let path = outside.path().to_path_buf();
    let approved = ResourceBinding::new(
        display_path(&path),
        ResourceIdentity::snapshot(digest(b"missing")).unwrap(),
    )
    .unwrap();
    assert!(store
        .seal(
            &execution,
            source.path(),
            &[DockerSnapshotRequest::new(approved, 8, 1).unwrap()],
            8,
        )
        .is_err());

    let approved = ResourceBinding::new(
        display_path(&source.path().join("a.txt")),
        ResourceIdentity::snapshot(digest(b"abcd")).unwrap(),
    )
    .unwrap();
    assert!(store
        .seal(
            &execution,
            source.path(),
            &[DockerSnapshotRequest::new(approved, 3, 1).unwrap()],
            3,
        )
        .is_err());

    let hardlink = source.path().join("hardlink.txt");
    std::fs::hard_link(source.path().join("a.txt"), &hardlink).unwrap();
    let approved = ResourceBinding::new(
        display_path(&hardlink),
        ResourceIdentity::snapshot(digest(b"abcd")).unwrap(),
    )
    .unwrap();
    assert!(store
        .seal(
            &ExecutionIdentity::new(),
            source.path(),
            &[DockerSnapshotRequest::new(approved, 4, 1).unwrap()],
            4,
        )
        .is_err());
}

#[test]
fn validates_tar_before_publishing_an_opaque_output_candidate() {
    let service = tempfile::tempdir().unwrap();
    let store = DockerSnapshotStore::new(policy(service.path()), 16).unwrap();
    let execution = ExecutionIdentity::new();
    let valid = tar_with_file("result.txt", b"answer");
    let candidate = store
        .stage_output_tar(
            &execution,
            Cursor::new(valid),
            DockerOutputLimits::new(6, 1, 2).unwrap(),
        )
        .unwrap();
    assert_eq!(
        std::fs::read(candidate.root().join("result.txt")).unwrap(),
        b"answer"
    );
    assert!(candidate.handle_token().starts_with("docker-output:v1:"));
    candidate.revalidate().unwrap();
    std::fs::write(candidate.root().join("result.txt"), b"answer!").unwrap();
    assert!(candidate.revalidate().is_err());

    let traversal = tar_with_raw_path("../escape", b"x");
    assert!(store
        .stage_output_tar(
            &ExecutionIdentity::new(),
            Cursor::new(traversal),
            DockerOutputLimits::new(16, 2, 4).unwrap(),
        )
        .is_err());

    let duplicate = tar_with_files(&[("same", b"a"), ("same", b"b")]);
    assert!(store
        .stage_output_tar(
            &ExecutionIdentity::new(),
            Cursor::new(duplicate),
            DockerOutputLimits::new(16, 2, 4).unwrap(),
        )
        .is_err());
}

#[test]
fn snapshot_copy_walk_does_not_collect_an_unbounded_directory_before_budgeting() {
    let source = include_str!("../src/sandbox/docker/snapshot.rs");
    assert!(
        !source.contains(".collect::<Result<Vec<_>, _>>()"),
        "snapshot copy must consume read_dir incrementally so max_entries can stop the walk"
    );
    assert!(
        !source.contains("File::open(source)"),
        "snapshot inputs must use the no-follow stable regular-file opener"
    );
    assert!(source.contains("open_regular_file_no_follow(source)"));
}

fn tar_with_file(path: &str, bytes: &[u8]) -> Vec<u8> {
    tar_with_files(&[(path, bytes)])
}

fn tar_with_files(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut archive);
        for (path, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            builder.append_data(&mut header, path, *bytes).unwrap();
        }
        builder.finish().unwrap();
    }
    archive
}

fn tar_with_raw_path(path: &str, bytes: &[u8]) -> Vec<u8> {
    let mut archive = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut archive);
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        header.as_mut_bytes()[..100].fill(0);
        header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        header.set_cksum();
        builder.append(&header, bytes).unwrap();
        builder.finish().unwrap();
    }
    archive
}

fn directory_digest(path: &std::path::Path) -> SecurityDigest {
    // The snapshot contract defines this digest; duplicate the tiny fixture calculation here
    // so the public API is exercised with independently supplied approved identities.
    let mut records = Vec::new();
    for entry in walkdir_for_test(path, path) {
        records.push(entry);
    }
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

fn walkdir_for_test(
    root: &std::path::Path,
    directory: &std::path::Path,
) -> Vec<(u8, String, Vec<u8>)> {
    let mut result = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            result.push((b'd', relative, Vec::new()));
            result.extend(walkdir_for_test(root, &path));
        } else {
            result.push((b'f', relative, std::fs::read(path).unwrap()));
        }
    }
    result
}
