use std::{path::Path, process::Command};

use anyhow::{ensure, Result};
use tempfile::TempDir;
use zen_agent_git_query::open_snapshot_repository;

fn fixture_git(root: &Path, args: &[&str]) -> Result<String> {
    let executable = std::path::PathBuf::from(
        std::env::var_os("ZEN_AGENT_TEST_GIT")
            .ok_or_else(|| anyhow::anyhow!("fixture.git_missing"))?,
    );
    ensure!(
        executable.is_absolute() && executable.is_file(),
        "fixture.git_unverified_path"
    );
    let mut command = Command::new(executable);
    command
        .args(["-c", "core.hooksPath=", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("empty-config"))
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z");
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    let result = command.output()?;
    ensure!(result.status.success(), "fixture.git_failed");
    ensure!(
        result.stdout.len() <= 4096 && result.stderr.len() <= 4096,
        "fixture.git_output_limit"
    );
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn ordinary_fixture() -> Result<(TempDir, String)> {
    let root = TempDir::new()?;
    std::fs::write(root.path().join("empty-config"), "")?;
    fixture_git(root.path(), &["init", "--initial-branch=main"])?;
    std::fs::write(root.path().join("notes.txt"), "hello\n")?;
    fixture_git(root.path(), &["add", "--", "notes.txt"])?;
    fixture_git(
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
    let head = fixture_git(root.path(), &["rev-parse", "HEAD"])?;
    std::fs::write(root.path().join("notes.txt"), "hello staged\n")?;
    fixture_git(root.path(), &["add", "--", "notes.txt"])?;
    std::fs::write(root.path().join("notes.txt"), "hello working\n")?;
    std::fs::write(root.path().join("untracked.txt"), "untracked\n")?;
    Ok((root, head))
}

#[test]
fn v0220_worker_opens_an_isolated_snapshot_and_resolves_head() -> Result<()> {
    let (root, expected_head) = ordinary_fixture()?;
    let repository = open_snapshot_repository(root.path())?;
    assert_eq!(repository.head_id()?.to_string(), expected_head);
    assert_eq!(
        repository.rev_parse_single("HEAD")?.to_string(),
        expected_head
    );
    Ok(())
}

#[test]
fn v0220_worker_traverses_only_the_fixture_commit() -> Result<()> {
    let (root, expected_head) = ordinary_fixture()?;
    let repository = open_snapshot_repository(root.path())?;
    let commits = repository
        .head_id()?
        .ancestors()
        .use_commit_graph(false)
        .all()?
        .map(|item| item.map(|info| info.id.to_string()))
        .collect::<gix::Result<Vec<_>>>()?;
    assert_eq!(commits, [expected_head]);
    assert_eq!(
        repository
            .head_commit()?
            .message_raw()
            .map_err(|_| anyhow::anyhow!("fixture.commit_invalid"))?
            .to_string(),
        "baseline\n"
    );
    Ok(())
}

#[test]
fn v0220_worker_reads_head_and_index_blobs_without_checkout() -> Result<()> {
    let (root, _) = ordinary_fixture()?;
    let repository = open_snapshot_repository(root.path())?;
    let tree = repository.head_commit()?.tree()?;
    let entry = tree
        .lookup_entry_by_path("notes.txt")?
        .expect("fixture HEAD entry");
    let blob = entry
        .object()?
        .try_into_blob()
        .map_err(|_| anyhow::anyhow!("fixture.blob_invalid"))?;
    assert_eq!(blob.data, b"hello\n");
    let index = repository.index()?;
    let entry = index
        .entry_by_path_and_stage("notes.txt".into(), gix::index::entry::Stage::Unconflicted)
        .expect("fixture index entry");
    let staged = repository
        .find_object(entry.id)?
        .try_into_blob()
        .map_err(|_| anyhow::anyhow!("fixture.blob_invalid"))?;
    assert_eq!(staged.data, b"hello staged\n");
    assert_eq!(
        std::fs::read(root.path().join("notes.txt"))?,
        b"hello working\n"
    );
    Ok(())
}

#[test]
fn v0220_worker_status_observes_staged_worktree_and_untracked_changes() -> Result<()> {
    let (root, _) = ordinary_fixture()?;
    let index_before = std::fs::read(root.path().join(".git/index"))?;
    let repository = open_snapshot_repository(root.path())?;
    let changes = repository
        .status(gix::progress::Discard)?
        .index_worktree_submodules(None)
        .index_worktree_rewrites(None)
        .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
        .untracked_files(gix::status::UntrackedFiles::Files)
        .into_iter(Vec::<gix::bstr::BString>::new())?
        .collect::<gix::Result<Vec<_>>>()?;
    assert!(changes
        .iter()
        .any(|item| matches!(item, gix::status::Item::TreeIndex(_))
            && item.location() == "notes.txt"));
    assert!(changes.iter().any(|item| matches!(item, gix::status::Item::IndexWorktree(change) if change.rela_path() == "notes.txt" && change.summary() == Some(gix::status::index_worktree::iter::Summary::Modified))));
    assert!(changes.iter().any(|item| matches!(item, gix::status::Item::IndexWorktree(change) if change.rela_path() == "untracked.txt" && change.summary() == Some(gix::status::index_worktree::iter::Summary::Added))));
    assert_eq!(std::fs::read(root.path().join(".git/index"))?, index_before);
    Ok(())
}

#[test]
fn v0220_worker_diffs_head_index_and_index_worktree_in_memory() -> Result<()> {
    let (root, _) = ordinary_fixture()?;
    let repository = open_snapshot_repository(root.path())?;
    let tree = repository.head_commit()?.tree()?;
    let head = tree
        .lookup_entry_by_path("notes.txt")?
        .expect("fixture tree entry")
        .object()?
        .try_into_blob()
        .map_err(|_| anyhow::anyhow!("fixture.blob_invalid"))?;
    let index = repository.index()?;
    let staged = repository
        .find_object(
            index
                .entry_by_path("notes.txt".into())
                .expect("fixture index entry")
                .id,
        )?
        .try_into_blob()
        .map_err(|_| anyhow::anyhow!("fixture.blob_invalid"))?;
    let working = std::fs::read_to_string(root.path().join("notes.txt"))?;
    let render = |before: &str, after: &str| {
        let input = gix::diff::blob::InternedInput::new(before, after);
        let diff = gix::diff::blob::diff_with_slider_heuristics(
            gix::diff::blob::Algorithm::Histogram,
            &input,
        );
        assert_eq!(diff.count_additions(), 1);
        assert_eq!(diff.count_removals(), 1);
        gix::diff::blob::UnifiedDiff::new(
            &diff,
            &input,
            gix::diff::blob::unified_diff::ConsumeBinaryHunk::new(String::new(), "\n"),
            Default::default(),
        )
        .consume()
        .expect("fixture diff")
    };
    assert_eq!(
        render(
            std::str::from_utf8(&head.data)?,
            std::str::from_utf8(&staged.data)?
        ),
        "@@ -1,1 +1,1 @@\n-hello\n+hello staged\n"
    );
    assert_eq!(
        render(std::str::from_utf8(&staged.data)?, &working),
        "@@ -1,1 +1,1 @@\n-hello staged\n+hello working\n"
    );
    Ok(())
}

#[test]
fn v0220_candidate_probe_reports_the_same_four_primitives() -> Result<()> {
    let (root, expected_head) = ordinary_fixture()?;
    let result = zen_agent_git_query::probe_fixture_primitives(root.path())?;
    assert_eq!(result.head, expected_head);
    assert_eq!(result.log, [expected_head]);
    assert_eq!(result.head_text, "hello\n");
    assert_eq!(
        result.staged_diff,
        "@@ -1,1 +1,1 @@\n-hello\n+hello staged\n"
    );
    assert_eq!(
        result.working_diff,
        "@@ -1,1 +1,1 @@\n-hello staged\n+hello working\n"
    );
    assert_eq!(result.staged_paths, ["notes.txt"]);
    assert!(result.working_paths.iter().any(|path| path == "notes.txt"));
    assert!(result
        .working_paths
        .iter()
        .any(|path| path == "untracked.txt"));
    Ok(())
}

#[test]
fn v0220_isolated_open_never_follows_includes_or_environment() -> Result<()> {
    let (root, expected_head) = ordinary_fixture()?;
    let mut config = std::fs::read_to_string(root.path().join(".git/config"))?;
    config.push_str("\n[include]\npath = /not-present/forbidden-config\n");
    std::fs::write(root.path().join(".git/config"), config)?;
    let repository = open_snapshot_repository(root.path())?;
    assert_eq!(
        repository.open_options().permissions,
        gix::open::Permissions::isolated()
    );
    assert_eq!(repository.head_id()?.to_string(), expected_head);
    Ok(())
}

#[test]
#[ignore = "requires a built static candidate and explicitly verified local Docker inputs"]
fn v0220_static_worker_runs_bounded_queries_inside_linux() -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::path::PathBuf;
    let required_path = |name| -> Result<PathBuf> {
        let path = PathBuf::from(
            std::env::var_os(name).ok_or_else(|| anyhow::anyhow!("gate.input_missing"))?,
        );
        ensure!(path.is_absolute() && path.is_file(), "gate.input_invalid");
        Ok(path)
    };
    let binary = required_path("ZEN_AGENT_TEST_STATIC_GIT")?;
    let docker = required_path("ZEN_AGENT_TEST_DOCKER")?;
    let image = std::env::var("ZEN_AGENT_TEST_SANDBOX_IMAGE")?;
    ensure!(
        image.starts_with("agentos/zen-agent-sandbox-init@sha256:")
            && image.len() == "agentos/zen-agent-sandbox-init@sha256:".len() + 64
            && image
                .rsplit(':')
                .next()
                .unwrap()
                .bytes()
                .all(|c| c.is_ascii_hexdigit()),
        "gate.image_unpinned"
    );
    let endpoint = std::env::var("ZEN_AGENT_TEST_DOCKER_ENDPOINT")?;
    ensure!(
        endpoint.starts_with("npipe:////./pipe/") || endpoint.starts_with("unix:///"),
        "gate.endpoint_invalid"
    );
    let bundle = TempDir::new()?;
    let entry = bundle.path().join("zen-agent-git-query");
    std::fs::copy(binary, &entry)?;
    let bytes = std::fs::read(&entry)?;
    let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
    std::fs::write(
        bundle.path().join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1", "platform":"linux", "entry":"zen-agent-git-query", "entry_sha256":digest,
            "interpreter":null, "dependencies":[]
        }))?,
    )?;
    zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify_linux_abi(
        bundle.path(),
        "linux/amd64",
    )
    .map_err(|_| anyhow::anyhow!("gate.static_abi_rejected"))?;
    assert!(
        zen_agent_sandbox_init::WorkloadBundleManifest::load_and_verify_linux_abi(
            bundle.path(),
            "linux/arm64"
        )
        .is_err()
    );
    let (root, expected_head) = ordinary_fixture()?;
    let source_before = hash_fixture(root.path())?;
    let container_name = format!("zen-v0220-m3-probe-{}", std::process::id());
    let docker_command = || {
        let mut command = Command::new(&docker);
        command
            .args(["--host", &endpoint])
            .env_clear()
            .env("HOME", bundle.path())
            .env("USERPROFILE", bundle.path());
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    };
    struct ContainerCleanup<'a, F: Fn() -> Command> {
        command: &'a F,
        name: &'a str,
    }
    impl<F: Fn() -> Command> Drop for ContainerCleanup<'_, F> {
        fn drop(&mut self) {
            let _ = (self.command)().args(["rm", "--force", self.name]).output();
        }
    }
    let _container_cleanup = ContainerCleanup {
        command: &docker_command,
        name: &container_name,
    };
    let inspection = docker_command()
        .args(["image", "inspect", "--format", "{{.Id}}", &image])
        .output()?;
    ensure!(inspection.status.success(), "gate.image_missing");
    assert_eq!(
        String::from_utf8(inspection.stdout)?.trim(),
        image.rsplit('@').next().unwrap()
    );
    use zen_agent_domain::{
        ReadonlyGitDiffScope, ReadonlyGitQueryKind, ReadonlyGitQueryWire,
        READONLY_GIT_QUERY_REVISION,
    };
    let cases = [
        (
            ReadonlyGitQueryKind::Status,
            ReadonlyGitDiffScope::WorkingTree,
        ),
        (ReadonlyGitQueryKind::Log, ReadonlyGitDiffScope::WorkingTree),
        (
            ReadonlyGitQueryKind::Diff,
            ReadonlyGitDiffScope::WorkingTree,
        ),
        (ReadonlyGitQueryKind::Diff, ReadonlyGitDiffScope::Staged),
        (
            ReadonlyGitQueryKind::Show,
            ReadonlyGitDiffScope::WorkingTree,
        ),
    ];
    for (kind, scope) in cases {
        let query = ReadonlyGitQueryWire {
            schema_revision: READONLY_GIT_QUERY_REVISION.into(),
            query_kind: kind,
            ref_name: (kind == ReadonlyGitQueryKind::Show).then(|| "HEAD".into()),
            pathspecs: if kind == ReadonlyGitQueryKind::Show {
                vec!["notes.txt".into()]
            } else {
                vec![]
            },
            include_branch: true,
            max_count: 20,
            scope,
            max_output_bytes: 65_536,
        };
        let mut child = docker_command()
            .args([
                "run",
                "--rm",
                "--name",
                &container_name,
                "--pull=never",
                "--network=none",
                "--read-only",
                "--interactive",
                "--user",
                "65532:65532",
                "--memory",
                "512m",
                "--cpus",
                "1",
                "--pids-limit",
                "32",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--mount",
                &format!("type=bind,src={},dst=/probe,readonly", entry.display()),
                "--mount",
                &format!(
                    "type=bind,src={},dst=/workspace,readonly",
                    root.path().display()
                ),
                "--entrypoint",
                "/probe",
                &image,
                "--protocol",
                READONLY_GIT_QUERY_REVISION,
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&query)?)?;
        let result = child.wait_with_output()?;
        // The named synthetic container is owned by this test, including failed runs.
        let cleanup = docker_command()
            .args(["rm", "--force", &container_name])
            .output()?;
        ensure!(
            result.stdout.len() <= 65_536 && result.stderr.len() <= 4096,
            "gate.output_budget"
        );
        ensure!(
            result.status.success(),
            "gate.linux_probe_failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let report: zen_agent_domain::ReadonlyGitQueryOutput =
            serde_json::from_slice(&result.stdout)?;
        assert_eq!(
            report.summary.state,
            zen_agent_domain::ReadonlyGitOutputState::Ready
        );
        match kind {
            ReadonlyGitQueryKind::Status => {
                assert!(
                    report.output_text.contains("MM notes.txt")
                        && report.output_text.contains("?? untracked.txt")
                );
            }
            ReadonlyGitQueryKind::Log => {
                assert!(
                    report.output_text.contains(&expected_head)
                        && report.output_text.contains("baseline")
                );
            }
            ReadonlyGitQueryKind::Diff if scope == ReadonlyGitDiffScope::Staged => {
                assert!(report.output_text.contains("-hello\n+hello staged\n"));
            }
            ReadonlyGitQueryKind::Diff => {
                assert!(report
                    .output_text
                    .contains("-hello staged\n+hello working\n"));
            }
            ReadonlyGitQueryKind::Show => {
                assert_eq!(report.output_text, "hello\n");
            }
        }
        println!(
            "linux_query={:?} scope={:?} bytes={} cleanup_exit={:?}",
            kind,
            scope,
            result.stdout.len(),
            cleanup.status.code()
        );
    }
    let remaining = docker_command()
        .args([
            "ps",
            "-a",
            "--filter",
            &format!("name=^/{container_name}$"),
            "--format",
            "{{.Names}}",
        ])
        .output()?;
    ensure!(
        remaining.status.success() && remaining.stdout.is_empty(),
        "gate.container_cleanup_failed"
    );
    assert_eq!(hash_fixture(root.path())?, source_before);
    println!("static_abi=PASS linux_queries=PASS query_count=5 source_unchanged=PASS cleanup=PASS worker={}", digest);
    Ok(())
}

fn hash_fixture(root: &Path) -> Result<Vec<(std::path::PathBuf, String)>> {
    use sha2::{Digest, Sha256};
    let mut result = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                result.push((
                    entry.path().strip_prefix(root)?.to_owned(),
                    format!("{:x}", Sha256::digest(std::fs::read(entry.path())?)),
                ));
            }
        }
    }
    result.sort();
    Ok(result)
}
