use super::*;
use zen_agent_domain::ResourceIdentity;

#[test]
fn platform_selection_matches_supported_filesystems() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    #[cfg(any(target_os = "linux", windows))]
    assert_eq!(
        platform::canonical_plain_directory(root.path())?,
        root.path().canonicalize()?
    );
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let policy = crate::inspect_docker_service_root_policy(root.path())?;
        let result = FilesystemWorkspaceOutputBroker::from_docker_service_root_policy(
            policy,
            BackendGeneration::new(1)?,
        );
        assert!(matches!(result, Err(e) if e.code() == SandboxErrorCode::BackendUnavailable));
        assert_eq!(std::fs::read_dir(root.path())?.count(), 0);
    }
    Ok(())
}

#[test]
fn unsupported_backend_rejects_reads_and_mutations_without_touching_files() -> anyhow::Result<()> {
    fn denied<T>(value: Result<T, SandboxRuntimeError>) {
        assert!(matches!(value, Err(e) if e.code() == SandboxErrorCode::BackendUnavailable));
    }
    let root = tempfile::tempdir()?;
    let workspace = root.path().join("workspace");
    let candidate = root.path().join("job/output.staging");
    std::fs::create_dir(&workspace)?;
    std::fs::create_dir_all(&candidate)?;
    std::fs::write(candidate.join("item"), b"new")?;
    std::fs::write(workspace.join("item"), b"old")?;
    let digest = SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))?;
    let binding = ResourceBinding::new(
        "/workspace/item",
        ResourceIdentity::snapshot(digest.clone())?,
    )?;

    denied(unsupported::canonical_plain_directory(root.path()));
    denied(unsupported::verify_descendant_directory(
        root.path(),
        &candidate,
    ));
    denied(unsupported::capture_directory_binding(&workspace));
    denied(unsupported::capture_file_binding(&workspace, "item", 3));
    denied(unsupported::read_candidate_file(
        root.path(),
        &candidate,
        "item",
        3,
    ));
    denied(unsupported::create_no_replace(
        &candidate, &workspace, "new", &digest, 3,
    ));
    denied(unsupported::replace_exact(
        &candidate, &workspace, "item", &digest, &binding, &digest, 3,
    ));
    denied(unsupported::discard_candidate(root.path(), &candidate));
    assert_eq!(std::fs::read(candidate.join("item"))?, b"new");
    assert_eq!(std::fs::read(workspace.join("item"))?, b"old");
    assert!(!workspace.join("new").exists());
    Ok(())
}
