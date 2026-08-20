use std::path::PathBuf;

use anyhow::Result;
use zen_agent_app::{RuntimeTestBuilder, StartSessionInput};

#[tokio::test]
async fn session_workspace_binding_accepts_legacy_root_and_nested_directory() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let nested = root.join("project-a");
    std::fs::create_dir_all(&nested)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.clone())
        .build_app()
        .await?;
    let root = root.canonicalize()?;
    let nested = nested.canonicalize()?;

    let legacy = app.session().start_session().await?;
    assert_eq!(legacy.authorization_root, root);
    assert_eq!(legacy.working_directory, legacy.authorization_root);

    let scoped = app
        .session()
        .start_session_with_input(StartSessionInput {
            requested_working_directory: Some(nested.clone()),
        })
        .await?;
    assert_eq!(scoped.authorization_root, legacy.authorization_root);
    assert_eq!(scoped.working_directory, nested);

    let fetched = app
        .session()
        .get_session(scoped.session_id.clone())
        .await?
        .expect("started session");
    assert_eq!(fetched.authorization_root, scoped.authorization_root);
    assert_eq!(fetched.working_directory, scoped.working_directory);
    let listed = app
        .session()
        .list_sessions(100, None)
        .await?
        .items
        .into_iter()
        .find(|item| item.session_id == scoped.session_id)
        .expect("listed session");
    assert_eq!(listed.authorization_root, scoped.authorization_root);
    assert_eq!(listed.working_directory, scoped.working_directory);
    let interrupted = app
        .session()
        .interrupt_session(scoped.session_id.clone())
        .await?;
    assert_eq!(interrupted.authorization_root, scoped.authorization_root);
    assert_eq!(interrupted.working_directory, scoped.working_directory);
    let resumed = app.session().resume_session(scoped.session_id).await?;
    assert_eq!(resumed.authorization_root, scoped.authorization_root);
    assert_eq!(resumed.working_directory, scoped.working_directory);
    Ok(())
}

#[tokio::test]
async fn prompt_uses_working_directory_in_system_message_only() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let cwd = root.join("project-a");
    std::fs::create_dir_all(&cwd)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root)
        .build_memory_aware()
        .await?;
    let session = app
        .session()
        .start_session_with_input(StartSessionInput {
            requested_working_directory: Some(cwd.clone()),
        })
        .await?;
    let prompt = "inspect the current project";
    let messages = app
        .submit_prompt_and_capture_messages(session.session_id, prompt.to_owned())
        .await?;

    let system = zen_agent_app::combined_system_message_content(&messages);
    assert!(system.contains(&format!(
        "Working directory: `{}`.",
        cwd.canonicalize()?.display()
    )));
    let user = messages.last().expect("user message");
    assert_eq!(user.content, prompt);
    assert!(!user.content.contains("Working directory:"));
    Ok(())
}

#[tokio::test]
async fn session_workspace_binding_rejects_invalid_paths_without_creating_a_session() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let sibling = temp.path().join("workspace-other");
    let file = root.join("not-a-directory.txt");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&sibling)?;
    std::fs::write(&file, b"not a directory")?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.clone())
        .build_app()
        .await?;

    let cases = [
        (
            PathBuf::from("relative/project"),
            "session.working_directory.must_be_absolute",
        ),
        (root.join("missing"), "session.working_directory.not_found"),
        (file, "session.working_directory.not_directory"),
        (
            root.join("..").join(
                sibling
                    .file_name()
                    .expect("workspace sibling has a file name"),
            ),
            "session.working_directory.outside_authorization_root",
        ),
    ];

    for (requested, expected_error) in cases {
        let before = app.session().list_sessions(100, None).await?.items.len();
        let error = app
            .session()
            .start_session_with_input(StartSessionInput {
                requested_working_directory: Some(requested),
            })
            .await
            .expect_err("invalid working directory must fail admission");
        assert_eq!(error.to_string(), expected_error);
        let after = app.session().list_sessions(100, None).await?.items.len();
        assert_eq!(after, before, "failed admission created a session");
    }
    Ok(())
}

#[tokio::test]
async fn session_workspace_binding_rejects_link_escape_without_side_effects() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let outside = temp.path().join("outside");
    let link = root.join("escaped-link");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&outside)?;
    create_directory_link(&outside, &link)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root)
        .build_app()
        .await?;

    let error = app
        .session()
        .start_session_with_input(StartSessionInput {
            requested_working_directory: Some(link),
        })
        .await
        .expect_err("link escape must fail admission");
    assert_eq!(
        error.to_string(),
        "session.working_directory.outside_authorization_root"
    );
    assert!(app
        .session()
        .list_sessions(100, None)
        .await?
        .items
        .is_empty());
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn session_workspace_binding_accepts_windows_drive_case_and_separator_variants() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let nested = root.join("project-a");
    std::fs::create_dir_all(&nested)?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root)
        .build_app()
        .await?;
    let canonical_nested = nested.canonicalize()?;
    let rendered = canonical_nested.to_string_lossy();
    let rendered = rendered.strip_prefix(r"\\?\").unwrap_or(&rendered);
    let mut variant = rendered.replace('\\', "/");
    if variant.as_bytes().get(1) == Some(&b':') {
        variant.replace_range(0..1, &variant[0..1].to_ascii_lowercase());
    }

    let started = app
        .session()
        .start_session_with_input(StartSessionInput {
            requested_working_directory: Some(PathBuf::from(variant)),
        })
        .await?;
    assert_eq!(started.working_directory, canonical_nested);
    Ok(())
}

#[cfg(unix)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

#[cfg(windows)]
fn create_directory_link(target: &std::path::Path, link: &std::path::Path) -> Result<()> {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()?;
    anyhow::ensure!(
        output.status.success(),
        "failed to create Windows junction: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
