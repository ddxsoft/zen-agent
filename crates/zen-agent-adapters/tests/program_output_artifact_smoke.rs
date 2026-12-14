//! v0.30.2 redacted large-output artifact store: isolation, truncation caps,
//! session-scoped slice reads, and cleanup.

use std::fs;
use std::path::Path;

use zen_agent_adapters::LocalProgramOutputArtifactStore;
use zen_agent_domain::ProgramOutputStream;
use zen_agent_ports::{
    ProgramOutputArtifactPort, ReadProgramOutputSliceQuery, StoreProgramOutputCommand,
};

fn store(profile: &Path) -> LocalProgramOutputArtifactStore {
    LocalProgramOutputArtifactStore::new(profile).expect("artifact store root")
}

fn command(run_id: &str, stdout: &str, stderr: &str, max_bytes: u64) -> StoreProgramOutputCommand {
    StoreProgramOutputCommand {
        workspace_id: "ws-1".to_owned(),
        session_id: "sess-1".to_owned(),
        run_id: run_id.to_owned(),
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
        redacted_secret_count: 2,
        executor_truncated: false,
        max_bytes,
    }
}

fn query(stream: ProgramOutputStream, offset_bytes: u64, limit_bytes: u64) -> ReadProgramOutputSliceQuery {
    ReadProgramOutputSliceQuery {
        workspace_id: "ws-1".to_owned(),
        session_id: "sess-1".to_owned(),
        run_id: "run_01".to_owned(),
        stream,
        offset_bytes,
        limit_bytes,
        grep_pattern: None,
    }
}

#[tokio::test]
async fn stores_redacted_outputs_under_runtime_outputs_with_truncation_cap_and_zero_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let artifacts = store(profile)
        .store_run_output(command(
            "run_01",
            &"a".repeat(200_000),
            "stderr-body",
            4 * 1024 * 1024,
        ))
        .await
        .expect("store run output");

    assert_eq!(artifacts.artifact_id, "run_01");
    assert_eq!(artifacts.stdout_path, "program-outputs/run_01.stdout");
    assert_eq!(artifacts.stderr_path, "program-outputs/run_01.stderr");
    assert_eq!(artifacts.stdout_bytes, 200_000);
    assert_eq!(artifacts.stderr_bytes, "stderr-body".len() as u64);
    assert_eq!(artifacts.redacted_secret_count, 2);
    assert!(!artifacts.artifact_truncated);

    // Physically isolated under `<profile>/runtime-outputs/<ws>/<session>/`.
    let stdout_path = profile
        .join("runtime-outputs")
        .join("ws-1")
        .join("sess-1")
        .join("run_01.stdout");
    let stderr_path = profile
        .join("runtime-outputs")
        .join("ws-1")
        .join("sess-1")
        .join("run_01.stderr");
    assert_eq!(fs::read(&stdout_path).unwrap().len(), 200_000);
    assert_eq!(fs::read_to_string(&stderr_path).unwrap(), "stderr-body");

    // Nothing is written outside the runtime-outputs root, and `.zen-agent/` is
    // never created or touched.
    assert!(!profile.join(".zen-agent").exists());
    let top_level: Vec<String> = fs::read_dir(profile)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(top_level, vec!["runtime-outputs".to_owned()]);

    // Per-stream ceiling truncates the tail and flags the artifact.
    let truncated = store(profile)
        .store_run_output(command("run_02", &"b".repeat(8_000), "", 4_096))
        .await
        .expect("store truncated output");
    assert_eq!(truncated.stdout_bytes, 4_096);
    assert!(truncated.artifact_truncated);
    assert_eq!(
        fs::read(profile.join("runtime-outputs/ws-1/sess-1/run_02.stdout"))
            .unwrap()
            .len(),
        4_096
    );

    // Path-traversal and separator ids fail closed without writing anything.
    for (workspace_id, session_id, run_id) in [
        ("../escape", "sess-1", "run_03"),
        ("ws-1", "sess/1", "run_03"),
        ("ws-1", "sess-1", "run\\03"),
        ("ws-1", "sess-1", ".."),
        ("", "sess-1", "run_03"),
    ] {
        let rejected = store(profile)
            .store_run_output(StoreProgramOutputCommand {
                workspace_id: workspace_id.to_owned(),
                session_id: session_id.to_owned(),
                run_id: run_id.to_owned(),
                stdout: "nope".to_owned(),
                stderr: String::new(),
                redacted_secret_count: 0,
                executor_truncated: false,
                max_bytes: 4096,
            })
            .await;
        assert!(
            rejected.is_err(),
            "ids ({workspace_id:?}, {session_id:?}, {run_id:?}) must be rejected"
        );
    }
    assert!(!profile.join("escape").exists());

    // An executor that already dropped output must surface that in the artifact
    // metadata even though the persisted bytes fit the store's own ceiling.
    let executor_capped = store(profile)
        .store_run_output(StoreProgramOutputCommand {
            executor_truncated: true,
            ..command("run_03", "short", "", 4096)
        })
        .await
        .expect("store executor-truncated output");
    assert!(
        executor_capped.artifact_truncated,
        "executor truncation must propagate into artifact_truncated"
    );
    assert!(!executor_capped.stdout_path.is_empty());
    assert!(!profile.join("runtime-outputs").join("ws-1").join("sess").exists());
}

#[tokio::test]
async fn read_slice_enforces_session_ownership_32k_cap_and_grep_filter() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let store = store(profile);
    let body: String = (0..2000)
        .map(|index| format!("line-{index:03}: payload payload payload\n"))
        .collect();
    let body_len = body.len() as u64;
    store
        .store_run_output(command("run_01", &body, "warn: something\n", 4 * 1024 * 1024))
        .await
        .expect("store run output");

    // Cross-session reads are refused even with the right run id.
    let mut cross_session = query(ProgramOutputStream::Stdout, 0, 1024);
    cross_session.session_id = "sess-other".to_owned();
    assert!(store.read_slice(cross_session).await.is_err());
    let mut cross_workspace = query(ProgramOutputStream::Stdout, 0, 1024);
    cross_workspace.workspace_id = "ws-other".to_owned();
    assert!(store.read_slice(cross_workspace).await.is_err());

    // A single read never exceeds the 32 KiB ceiling.
    let capped = store
        .read_slice(query(ProgramOutputStream::Stdout, 0, 1024 * 1024))
        .await
        .expect("read capped slice");
    assert_eq!(capped.offset_bytes, 0);
    assert_eq!(capped.total_bytes, body_len);
    assert!(capped.content.len() <= 32 * 1024);
    assert!(capped.truncated);
    assert_eq!(capped.next_offset_bytes, capped.content.len() as u64);

    // Offset windows page through the artifact without overlap.
    let first = store
        .read_slice(query(ProgramOutputStream::Stdout, 0, 64))
        .await
        .expect("first page");
    let second = store
        .read_slice(query(ProgramOutputStream::Stdout, first.next_offset_bytes, 64))
        .await
        .expect("second page");
    assert_eq!(first.content, body[..64].to_owned());
    assert_eq!(
        second.content,
        body[64..64 + second.content.len()].to_owned()
    );
    assert_ne!(first.content, second.content);

    // Grep keeps only matching lines, still within the byte ceiling.
    let mut grep = query(ProgramOutputStream::Stdout, 0, 32 * 1024);
    grep.grep_pattern = Some("line-01".to_owned());
    let matched = store.read_slice(grep).await.expect("grep read");
    assert!(matched.content.contains("line-010:"));
    assert!(matched.content.contains("line-019:"));
    assert!(!matched.content.contains("line-020:"));
    assert!(!matched.content.contains("line-009:"));

    // An over-long pattern is rejected rather than scanned.
    let mut too_long = query(ProgramOutputStream::Stdout, 0, 1024);
    too_long.grep_pattern = Some("x".repeat(257));
    assert!(store.read_slice(too_long).await.is_err());

    // Stderr uses the same ownership rules.
    let stderr = store
        .read_slice(query(ProgramOutputStream::Stderr, 0, 1024))
        .await
        .expect("read stderr");
    assert_eq!(stderr.content, "warn: something\n");

    // Missing artifacts report not-found rather than leaking a path.
    let missing = store
        .read_slice(ReadProgramOutputSliceQuery {
            run_id: "run_missing".to_owned(),
            ..query(ProgramOutputStream::Stdout, 0, 1024)
        })
        .await;
    let error = missing.expect_err("missing artifact must fail").to_string();
    assert!(
        error.contains("program.output_not_found"),
        "unexpected error: {error}"
    );

    // Cleanup removes the whole session directory; reads then fail.
    assert_eq!(
        store.cleanup_session("ws-1", "sess-1").await.expect("cleanup"),
        2
    );
    assert!(!profile.join("runtime-outputs/ws-1/sess-1").exists());
    assert!(store
        .read_slice(query(ProgramOutputStream::Stdout, 0, 1024))
        .await
        .is_err());
    assert_eq!(
        store
            .cleanup_session("ws-1", "sess-1")
            .await
            .expect("idempotent cleanup"),
        0
    );
}

#[cfg(unix)]
#[tokio::test]
async fn read_slice_and_cleanup_refuse_symlinked_intermediate_directories() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path();
    let outside = profile.join("outside-target");
    fs::create_dir_all(outside.join("sess-1")).unwrap();
    fs::write(outside.join("sess-1").join("run_01.stdout"), "leaked").unwrap();
    fs::create_dir_all(profile.join("runtime-outputs")).unwrap();
    // A hostile layout: `<root>/ws-1` is a symlink to a directory outside the
    // artifact root. Slice reads and cleanups must refuse it instead of
    // following the parent component.
    symlink(&outside, profile.join("runtime-outputs").join("ws-1")).unwrap();

    let store = store(profile);
    assert!(store
        .read_slice(query(ProgramOutputStream::Stdout, 0, 64))
        .await
        .is_err());
    assert!(store.cleanup_session("ws-1", "sess-1").await.is_err());
    assert!(
        outside.join("sess-1").join("run_01.stdout").exists(),
        "cleanup must never delete outside the artifact root"
    );
}

#[tokio::test]
async fn grep_paginates_with_offset_bytes_and_cleanup_expired_sweeps_stale_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    store
        .store_run_output(StoreProgramOutputCommand {
            workspace_id: "ws-1".to_owned(),
            session_id: "sess-1".to_owned(),
            run_id: "run_grep".to_owned(),
            stdout: "match-1: alpha\nskip-line\nmatch-2: beta\nmatch-3: gamma\n".to_owned(),
            stderr: String::new(),
            redacted_secret_count: 0,
            executor_truncated: false,
            max_bytes: 1024,
        })
        .await
        .expect("store grep payload");

    let page1 = store
        .read_slice(ReadProgramOutputSliceQuery {
            run_id: "run_grep".to_owned(),
            grep_pattern: Some("match-".to_owned()),
            ..query(ProgramOutputStream::Stdout, 0, 20)
        })
        .await
        .expect("grep page 1");
    assert_eq!(page1.content, "match-1: alpha\n");
    assert!(page1.truncated);
    assert!(page1.next_offset_bytes > 0);

    let page2 = store
        .read_slice(ReadProgramOutputSliceQuery {
            run_id: "run_grep".to_owned(),
            grep_pattern: Some("match-".to_owned()),
            ..query(ProgramOutputStream::Stdout, page1.next_offset_bytes, 40)
        })
        .await
        .expect("grep page 2");
    assert_eq!(page2.content, "match-2: beta\nmatch-3: gamma\n");
    assert!(!page2.truncated);

    // Fresh files stay when max_age is 1 hour.
    assert_eq!(
        store
            .cleanup_expired(std::time::Duration::from_secs(3600))
            .await
            .expect("no-op sweep"),
        0
    );
    assert!(dir.path().join("runtime-outputs/ws-1/sess-1/run_grep.stdout").exists());

    // Zero max_age sweeps all stale regular artifacts and prunes empty session dirs.
    assert_eq!(
        store
            .cleanup_expired(std::time::Duration::ZERO)
            .await
            .expect("expired sweep"),
        2
    );
    assert!(!dir.path().join("runtime-outputs/ws-1").exists());
    assert!(dir.path().join("runtime-outputs").exists());
}
