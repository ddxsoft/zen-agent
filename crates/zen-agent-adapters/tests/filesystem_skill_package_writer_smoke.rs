use anyhow::Result;
use std::sync::Arc;
use zen_agent_ports::{SkillPackageWriteError, SkillPackageWriteRequest, SkillPackageWriterPort};

fn request(
    workspace_root: &std::path::Path,
    name: &str,
    skill_md: &[u8],
) -> SkillPackageWriteRequest {
    SkillPackageWriteRequest {
        workspace_root: workspace_root.to_path_buf(),
        name: name.to_owned(),
        skill_md: skill_md.to_vec(),
    }
}

fn staging_entries(skills_root: &std::path::Path) -> Result<Vec<String>> {
    if !skills_root.exists() {
        return Ok(Vec::new());
    }
    let mut entries = std::fs::read_dir(skills_root)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().to_string()))
        .collect::<Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries
        .into_iter()
        .filter(|entry| entry.starts_with(".zen-agent-authoring-"))
        .collect())
}

#[tokio::test]
async fn writer_creates_missing_skills_root_and_publishes_one_package() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let bytes = b"---\nname: docs-helper\ndescription: Docs.\nversion: 0.1.0\ncategory: writing\n---\nBody.\n";
    let writer = zen_agent_adapters::FilesystemSkillPackageWriter::default();

    let receipt = writer
        .create_new(request(temp.path(), "docs-helper", bytes))
        .await?;

    assert_eq!(receipt.relative_package_path, "skills/docs-helper");
    assert_eq!(
        std::fs::read(temp.path().join("skills/docs-helper/SKILL.md"))?,
        bytes
    );
    assert_eq!(
        staging_entries(&temp.path().join("skills"))?,
        Vec::<String>::new()
    );
    Ok(())
}

#[tokio::test]
async fn writer_never_overwrites_an_existing_target() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let target = temp.path().join("skills/docs-helper");
    std::fs::create_dir_all(&target)?;
    std::fs::write(target.join("SKILL.md"), b"old")?;
    let writer = zen_agent_adapters::FilesystemSkillPackageWriter::default();

    let error = writer
        .create_new(request(temp.path(), "docs-helper", b"new"))
        .await
        .unwrap_err();

    assert_eq!(error, SkillPackageWriteError::AlreadyExists);
    assert_eq!(std::fs::read(target.join("SKILL.md"))?, b"old");
    assert_eq!(
        staging_entries(&temp.path().join("skills"))?,
        Vec::<String>::new()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_create_has_exactly_one_winner() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let writer = Arc::new(zen_agent_adapters::FilesystemSkillPackageWriter::default());
    let left_writer = Arc::clone(&writer);
    let right_writer = Arc::clone(&writer);
    let left_request = request(temp.path(), "docs-helper", b"left");
    let right_request = request(temp.path(), "docs-helper", b"right");

    let (left, right) = tokio::join!(
        async move { left_writer.create_new(left_request).await },
        async move { right_writer.create_new(right_request).await }
    );

    let successes = [&left, &right]
        .iter()
        .filter(|result| result.is_ok())
        .count();
    let conflicts = [left, right]
        .into_iter()
        .filter(|result| matches!(result, Err(SkillPackageWriteError::AlreadyExists)))
        .count();
    assert_eq!(successes, 1);
    assert_eq!(conflicts, 1);
    assert!(temp.path().join("skills/docs-helper/SKILL.md").is_file());
    assert_eq!(
        staging_entries(&temp.path().join("skills"))?,
        Vec::<String>::new()
    );
    Ok(())
}

#[tokio::test]
async fn failed_publication_leaves_no_catalog_visible_partial_package() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let writer =
        zen_agent_adapters::FilesystemSkillPackageWriter::with_fail_before_publish_for_test();

    let error = writer
        .create_new(request(temp.path(), "docs-helper", b"body"))
        .await
        .unwrap_err();

    assert_eq!(error, SkillPackageWriteError::PublishFailed);
    assert!(!temp.path().join("skills/docs-helper").exists());
    assert_eq!(
        staging_entries(&temp.path().join("skills"))?,
        Vec::<String>::new()
    );
    let entries = std::fs::read_dir(temp.path().join("skills"))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert!(entries.is_empty());
    Ok(())
}

#[tokio::test]
async fn writer_rejects_a_symlinked_skills_root_escape() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    if create_dir_symlink(outside.path(), temp.path().join("skills")).is_err() {
        return Ok(());
    }
    let writer = zen_agent_adapters::FilesystemSkillPackageWriter::default();

    let error = writer
        .create_new(request(temp.path(), "docs-helper", b"body"))
        .await
        .unwrap_err();

    assert_eq!(error, SkillPackageWriteError::InvalidTarget);
    assert!(!outside.path().join("docs-helper").exists());
    Ok(())
}

#[cfg(unix)]
fn create_dir_symlink(
    original: impl AsRef<std::path::Path>,
    link: impl AsRef<std::path::Path>,
) -> std::io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

#[cfg(windows)]
fn create_dir_symlink(
    original: impl AsRef<std::path::Path>,
    link: impl AsRef<std::path::Path>,
) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(original, link)
}
