use anyhow::{ensure, Result};
use std::path::Path;
use zen_agent_adapters::{
    parse_safe_repository_config, prepare_readonly_git_snapshot, ReadonlyGitSnapshotLimits,
};

fn git(root: &Path, arguments: &[&str]) -> Result<()> {
    fixture_git(root, arguments).map(|_| ())
}
fn fixture_git(root: &Path, arguments: &[&str]) -> Result<String> {
    let executable = std::path::PathBuf::from(
        std::env::var_os("ZEN_AGENT_TEST_GIT")
            .ok_or_else(|| anyhow::anyhow!("fixture.git_missing"))?,
    );
    ensure!(
        executable.is_absolute() && executable.is_file(),
        "fixture.git_unverified_path"
    );
    let mut command = std::process::Command::new(executable);
    command
        .args(["-c", "core.hooksPath=", "-c", "maintenance.auto=false"])
        .args(arguments)
        .current_dir(root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty-config"))
        .env("HOME", root)
        .env("USERPROFILE", root);
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    let output = command.output()?;
    ensure!(output.status.success(), "fixture.git_failed");
    ensure!(
        output.stdout.len() <= 4096 && output.stderr.len() <= 4096,
        "fixture.git_output_limit"
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
fn fixture() -> Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("empty-config"), "")?;
    git(root.path(), &["init", "--initial-branch=main"])?;
    std::fs::write(root.path().join("notes.txt"), "hello\n")?;
    std::fs::write(root.path().join(".env"), "V0220_SYNTHETIC_SECRET\n")?;
    git(root.path(), &["add", "--", "notes.txt", ".env"])?;
    git(
        root.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "baseline",
        ],
    )?;
    std::fs::write(root.path().join("notes.txt"), "hello changed\n")?;
    Ok(root)
}

#[test]
fn v0220_git_config_never_resolves_includes_or_filter_commands() {
    for input in [
        "[include]\npath = ../secret\n",
        "[includeIf \"gitdir:**\"]\npath = ../secret\n",
        "[filter \"evil\"]\nclean = touch marker\n",
        "[core]\nfsmonitor = touch marker\n",
        "[remote \"origin\"]\npromisor = true\n",
        "[extensions]\nobjectformat = sha256\n",
        "[core]\nworktree = ../outside\n",
        "[extensions]\nunknown = true\n",
    ] {
        assert!(
            parse_safe_repository_config(input.as_bytes()).is_err(),
            "{input}"
        );
    }
    assert!(parse_safe_repository_config(&vec![b' '; 65_537]).is_err());
}
#[test]
fn v0220_git_safe_config_discards_identity_and_remote_credentials() -> Result<()> {
    let entries = parse_safe_repository_config(b"[core]\nrepositoryformatversion=0\nfilemode=false\nbare=false\n[user]\nname=SYNTHETIC_IDENTITY\n[remote \"origin\"]\nurl=https://SYNTHETIC_TOKEN@example.invalid\n")?;
    assert!(entries
        .iter()
        .any(|e| e.key == "core.repositoryformatversion" && e.value == "0"));
    assert!(entries
        .iter()
        .any(|e| e.key == "core.filemode" && e.value == "false"));
    assert!(!format!("{entries:?}").contains("SYNTHETIC"));
    Ok(())
}
#[test]
fn v0220_git_snapshot_has_complete_objects_and_filtered_worktree() -> Result<()> {
    let source = fixture()?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    let prepared = prepare_readonly_git_snapshot(
        source.path(),
        source.path(),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    )?;
    assert_eq!(
        std::fs::read(prepared.root.join(".git/HEAD"))?,
        std::fs::read(source.path().join(".git/HEAD"))?
    );
    assert_eq!(
        std::fs::read(prepared.root.join(".git/index"))?,
        std::fs::read(source.path().join(".git/index"))?
    );
    assert!(prepared.root.join(".git/objects").is_dir());
    assert_eq!(
        std::fs::read(prepared.root.join("notes.txt"))?,
        b"hello changed\n"
    );
    assert!(!prepared.root.join(".env").exists());
    assert!(!prepared.root.join(".git/hooks").exists());
    assert_eq!(prepared.filtered_path_count, 1);
    prepared.revalidate()?;
    let path = prepared.root.clone();
    prepared.discard()?;
    assert!(!path.exists());
    Ok(())
}

#[test]
fn v0220_git_snapshot_preserves_local_exclude_without_attributes() -> Result<()> {
    let source = fixture()?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    std::fs::write(source.path().join(".git/info/exclude"), b"local.cache\n")?;
    let prepared = prepare_readonly_git_snapshot(
        source.path(),
        source.path(),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    )?;
    assert_eq!(
        std::fs::read(prepared.root.join(".git/info/exclude"))?,
        b"local.cache\n"
    );
    std::fs::write(source.path().join(".git/info/exclude"), b"changed.cache\n")?;
    assert!(prepared.revalidate().is_err());
    prepared.discard()?;
    std::fs::write(
        source.path().join(".git/info/attributes"),
        b"* filter=evil\n",
    )?;
    assert!(prepare_readonly_git_snapshot(
        source.path(),
        source.path(),
        staging.path(),
        ReadonlyGitSnapshotLimits::default()
    )
    .is_err());
    assert_eq!(std::fs::read_dir(staging.path())?.count(), 0);
    Ok(())
}
#[test]
fn v0220_git_snapshot_budget_failure_is_explicit_and_cleans_staging() -> Result<()> {
    let source = fixture()?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    for limits in [
        ReadonlyGitSnapshotLimits {
            max_bytes: 1,
            max_entries: 10_000,
        },
        ReadonlyGitSnapshotLimits {
            max_bytes: 268_435_456,
            max_entries: 1,
        },
    ] {
        let result =
            prepare_readonly_git_snapshot(source.path(), source.path(), staging.path(), limits);
        let error = match result {
            Ok(_) => panic!("incomplete snapshot accepted"),
            Err(e) => e,
        };
        assert_eq!(error.to_string(), "git.snapshot.budget_exceeded");
        assert_eq!(std::fs::read_dir(staging.path())?.count(), 0);
    }
    Ok(())
}

fn rejected(source: &Path, expected: &str) -> Result<()> {
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    let error = match prepare_readonly_git_snapshot(
        source,
        source,
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    ) {
        Ok(_) => panic!("unsafe repository accepted"),
        Err(error) => error,
    };
    assert_eq!(error.to_string(), expected);
    assert_eq!(std::fs::read_dir(staging.path())?.count(), 0);
    Ok(())
}

#[test]
fn v0220_git_snapshot_rejects_external_gitdir_common_dir_and_alternates() -> Result<()> {
    let external = tempfile::tempdir()?;
    std::fs::write(external.path().join(".git"), "gitdir: ../outside\n")?;
    rejected(external.path(), "git.repository.unsupported")?;
    for marker in [
        "commondir",
        "worktrees",
        "objects/info/alternates",
        "objects/info/http-alternates",
        "objects/pack/missing.promisor",
    ] {
        let source = fixture()?;
        std::fs::write(
            source.path().join(".git").join(marker),
            "../SYNTHETIC_OUTSIDE\n",
        )?;
        rejected(source.path(), "git.repository.unsupported")?;
    }
    Ok(())
}

#[test]
fn v0220_git_snapshot_config_never_executes_or_reads_include_targets() -> Result<()> {
    let source = fixture()?;
    let original = std::fs::read(source.path().join(".git/config"))?;
    for hostile in [
        "[include]\npath=definitely-missing-config\n",
        "[filter \"lfs\"]\nprocess=touch marker\n",
        "[core]\nfsmonitor=touch marker\n",
        "[remote \"origin\"]\npromisor=true\n",
        "[extensions]\npartialclone=origin\n",
        "[extensions]\nobjectformat=sha256\n",
    ] {
        let mut config = original.clone();
        config.extend_from_slice(hostile.as_bytes());
        std::fs::write(source.path().join(".git/config"), config)?;
        rejected(source.path(), "git.config.unsupported")?;
        assert!(!source.path().join("marker").exists());
    }
    Ok(())
}

#[test]
fn v0220_git_snapshot_rejects_tracked_links_and_nondefault_index_formats() -> Result<()> {
    let source = fixture()?;
    let object = fixture_git(source.path(), &["rev-parse", "HEAD:notes.txt"])?;
    git(
        source.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{object},tracked-link"),
        ],
    )?;
    rejected(source.path(), "git.repository.link_unsupported")?;
    let source = fixture()?;
    git(source.path(), &["update-index", "--index-version=4"])?;
    rejected(source.path(), "git.index.unsupported")?;
    let source = fixture()?;
    let mut index = std::fs::read(source.path().join(".git/index"))?;
    index[20] ^= 1;
    std::fs::write(source.path().join(".git/index"), index)?;
    rejected(source.path(), "git.index.invalid")?;
    Ok(())
}

#[test]
fn v0220_git_snapshot_binds_workspace_source_and_sealed_view() -> Result<()> {
    let first = fixture()?;
    let second = fixture()?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    let a = prepare_readonly_git_snapshot(
        first.path(),
        first.path(),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    )?;
    let b = prepare_readonly_git_snapshot(
        second.path(),
        second.path(),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    )?;
    assert_ne!(a.source_repository_identity, b.source_repository_identity);
    std::fs::write(first.path().join("notes.txt"), "source changed\n")?;
    assert_eq!(
        a.revalidate().unwrap_err().to_string(),
        "git.snapshot.resource_changed"
    );
    std::fs::write(b.root.join("notes.txt"), "snapshot changed\n")?;
    assert!(b.revalidate().is_err());
    a.discard()?;
    b.discard()?;
    assert_eq!(std::fs::read_dir(staging.path())?.count(), 0);
    Ok(())
}

#[test]
fn v0220_git_snapshot_discovers_ancestors_only_inside_authorization() -> Result<()> {
    let source = fixture()?;
    std::fs::create_dir(source.path().join("nested"))?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    let prepared = prepare_readonly_git_snapshot(
        source.path(),
        &source.path().join("nested"),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    )?;
    assert!(prepared.root.join("notes.txt").is_file());
    prepared.discard()?;
    let error = match prepare_readonly_git_snapshot(
        &source.path().join("nested"),
        &source.path().join("nested"),
        staging.path(),
        ReadonlyGitSnapshotLimits::default(),
    ) {
        Ok(_) => panic!("found unauthorized parent repo"),
        Err(error) => error,
    };
    assert_eq!(error.to_string(), "git.repository.not_found");
    Ok(())
}

#[test]
fn v0220_git_snapshot_rejects_hardlink_alias_and_cleans_on_drop() -> Result<()> {
    let source = fixture()?;
    std::fs::hard_link(
        source.path().join(".env"),
        source.path().join("innocent.txt"),
    )?;
    rejected(source.path(), "readiness.path.link_or_reparse")?;
    let source = fixture()?;
    let staging = tempfile::tempdir()?;
    protect_fixture(staging.path());
    {
        let prepared = prepare_readonly_git_snapshot(
            source.path(),
            source.path(),
            staging.path(),
            ReadonlyGitSnapshotLimits::default(),
        )?;
        prepared.revalidate()?;
    }
    assert_eq!(std::fs::read_dir(staging.path())?.count(), 0);
    Ok(())
}

#[test]
fn v0220_git_snapshot_rejects_case_aliases_of_git_control_files() -> Result<()> {
    for name in ["objects/info/Alternates", "CommonDir"] {
        let source = fixture()?;
        std::fs::write(
            source.path().join(".git").join(name),
            "../SYNTHETIC_OUTSIDE\n",
        )?;
        rejected(source.path(), "git.repository.unsupported")?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn protect_fixture(root: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}
#[cfg(windows)]
fn protect_fixture(root: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{SetFileSecurityW, DACL_SECURITY_INFORMATION};
    let owner = zen_agent_adapters::inspect_docker_service_root_policy(root)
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
    let path = root
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_ne!(
        unsafe { SetFileSecurityW(path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor) },
        0
    );
    unsafe { LocalFree(descriptor.cast()) };
}
