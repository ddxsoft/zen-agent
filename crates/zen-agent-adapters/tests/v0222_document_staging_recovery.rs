#[path = "support/document_dacl.rs"]
mod dacl;
use zen_agent_adapters::ReadonlyGitPrivateDirectory;

fn abandoned(root: &std::path::Path) -> std::path::PathBuf {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "create_view_without_running_drop"])
        .env("DOCUMENT_STAGING_TEST_ROOT", root)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::read_dir(root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

#[test]
#[ignore = "subprocess helper; releases OS handles without running Rust Drop"]
fn create_view_without_running_drop() {
    let root = std::env::var_os("DOCUMENT_STAGING_TEST_ROOT").expect("subprocess root");
    let view = ReadonlyGitPrivateDirectory::create(std::path::Path::new(&root)).unwrap();
    view.write_source_binding(b"private metadata").unwrap();
    std::process::exit(0);
}

#[test]
fn startup_recovers_private_views_and_preserves_unrecognized_entries() {
    let root = tempfile::tempdir().unwrap();
    dacl::protect_fixture_dacl(root.path());
    let path = abandoned(root.path());
    let foreign = root.path().join("git-execution-not-a-uuid");
    std::fs::create_dir(&foreign).unwrap();
    std::fs::write(foreign.join("keep"), b"keep").unwrap();
    assert_eq!(
        ReadonlyGitPrivateDirectory::recover_abandoned_before_admission(root.path()).unwrap(),
        1
    );
    assert!(!path.exists());
    assert_eq!(std::fs::read(foreign.join("keep")).unwrap(), b"keep");
}

#[test]
fn hard_linked_view_blocks_cleanup_and_preserves_outside_file() {
    let root = tempfile::tempdir().unwrap();
    dacl::protect_fixture_dacl(root.path());
    let outside = tempfile::tempdir().unwrap();
    let outside_file = outside.path().join("keep");
    std::fs::write(&outside_file, b"outside").unwrap();
    let path = abandoned(root.path());
    std::fs::hard_link(&outside_file, path.join("alias")).unwrap();
    assert!(ReadonlyGitPrivateDirectory::recover_abandoned_before_admission(root.path()).is_err());
    assert!(path.exists());
    assert_eq!(std::fs::read(outside_file).unwrap(), b"outside");
}
