use anyhow::{ensure, Result};
use std::path::Path;
pub fn git(root: &Path, args: &[&str]) -> Result<String> {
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
pub fn ordinary_fixture() -> Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("empty-config"), "")?;
    git(root.path(), &["init", "--initial-branch=main"])?;
    std::fs::write(root.path().join("notes.txt"), "hello\n")?;
    std::fs::write(root.path().join(".env"), "V0220_SYNTHETIC_HISTORY_SECRET\n")?;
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
    std::fs::write(root.path().join("staged.txt"), "staged content\n")?;
    git(root.path(), &["add", "--", "staged.txt"])?;
    std::fs::write(root.path().join("untracked.txt"), "untracked content\n")?;
    Ok(root)
}
