use anyhow::Result;
use std::sync::Arc;
use tempfile::TempDir;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::workspace::WorkspaceService;
use zen_agent_domain::{ActorContext, ExecutionOrigin, OrgRole, TeamUser, UserId};
use zen_agent_ports::TeamIdentityStorePort;

#[path = "support/workspace_legacy.rs"]
mod workspace_legacy;

#[path = "support/session_workspace.rs"]
mod session_workspace;

#[path = "support/workspace_delivery.rs"]
mod workspace_delivery;

#[path = "support/v0221_knowledge.rs"]
mod knowledge_fixture;

#[tokio::test]
async fn deliver_save_and_publish_preserve_fixed_bytes() -> Result<()> {
    workspace_delivery::deliver_save_and_publish_preserve_fixed_bytes().await
}

#[tokio::test]
async fn exported_research_note_is_searchable_from_a_configured_filesystem_source() -> Result<()> {
    let (temp, store, actor, containers) = session_workspace::fixture().await?;
    let workspace = WorkspaceService::new(store, temp.path().join("users"))?
        .with_session_containers(containers);
    let session = workspace.create_session(&actor, None, None).await?;
    workspace
        .prepare_session(&actor, &session.session_id, &[])
        .await?;
    let note = b"# Research note\nSource: https://docs.rs/guide\nFetched: 2026-12-11\nCitation: extracted excerpt\n\nOrchid telemetry summary.\n";
    std::fs::write(
        session
            .authorization_root
            .join("workspace/outputs/research-note.md"),
        note,
    )?;

    let saved = workspace
        .save_artifact(
            &actor,
            &session.session_id,
            zen_agent_domain::WorkspaceSaveInput {
                artifact_id: None,
                source_path: Some("/workspace/outputs/research-note.md".into()),
                logical_path: "research-note.md".into(),
                expected_version: None,
            },
        )
        .await?
        .file
        .expect("saved file version");
    let saved_note = workspace
        .read_file_version(
            &actor,
            &zen_agent_domain::WorkspaceId(session.workspace_id),
            &saved.file_id,
            saved.version,
        )
        .await?;
    assert_eq!(saved_note, note);

    let knowledge = knowledge_fixture::RetrievalFixture::filesystem().await?;
    std::fs::write(
        knowledge.temp.path().join("docs/research-note.md"),
        saved_note,
    )?;
    let searched = knowledge
        .app
        .session()
        .submit_prompt(
            knowledge.a.session_id.clone(),
            r#"tool:knowledge.search {"query":"Orchid telemetry","backend_ids":["docs"]}"#.into(),
        )
        .await?;
    let calls = knowledge
        .app
        .task()
        .list_task_tool_calls(searched.task_id)
        .await?;
    assert_eq!(calls[0].lifecycle_state, "SUCCEEDED");
    let output: serde_json::Value = serde_json::from_str(calls[0].output_json.as_ref().unwrap())?;
    assert!(output["hits"][0]["reference_id"].is_string(), "{output}");
    assert!(
        output["hits"][0].to_string().contains("Orchid telemetry"),
        "{output}"
    );
    Ok(())
}

#[tokio::test]
async fn selected_inputs_are_copied_once() -> Result<()> {
    session_workspace::selected_inputs_are_copied_once().await
}

#[tokio::test]
async fn container_slots_are_reserved_before_creation() -> Result<()> {
    session_workspace::container_slots_are_reserved_before_creation().await
}

#[tokio::test]
async fn unprepared_sessions_do_not_execute_tools() -> Result<()> {
    session_workspace::unprepared_sessions_do_not_execute_tools().await
}

#[tokio::test]
async fn legacy_migration_resumes_and_keeps_unknown_owners_closed() -> Result<()> {
    workspace_legacy::legacy_migration_resumes_and_keeps_unknown_owners_closed().await
}

#[tokio::test]
async fn upload_versions_are_private_and_cas() -> Result<()> {
    let temp = TempDir::new()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let mut actors = Vec::new();
    for (name, role) in [
        ("A", OrgRole::Member),
        ("B", OrgRole::Member),
        ("Admin", OrgRole::Admin),
    ] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let a = &actors[0];
    let b = &actors[1];
    let workspace = service.ensure_default(a).await?;
    let other = service.ensure_default(b).await?;
    let first = service
        .upload_file(
            a,
            &workspace.workspace_id,
            "reports/input.txt",
            None,
            b"first",
        )
        .await?;
    service
        .upload_file(b, &other.workspace_id, "reports/input.txt", None, b"other")
        .await?;
    let second = service
        .upload_file(
            a,
            &workspace.workspace_id,
            "reports/input.txt",
            Some(1),
            b"second",
        )
        .await?;
    assert_eq!((first.version, second.version), (1, 2));
    let error = service
        .upload_file(
            a,
            &workspace.workspace_id,
            "reports/input.txt",
            Some(1),
            b"stale",
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("workspace.version_conflict"),
        "{error:#}"
    );
    for actor in [&actors[1], &actors[2]] {
        let error = service
            .read_file_version(actor, &workspace.workspace_id, &first.file_id, 1)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("workspace.not_found"),
            "{error:#}"
        );
    }
    assert_eq!(
        service.list_files(a, &workspace.workspace_id).await?.len(),
        1
    );
    for path in ["../escape", "/absolute", "a//b", "a\\b", "C:/file"] {
        assert!(service
            .upload_file(a, &workspace.workspace_id, path, None, b"x")
            .await
            .is_err());
    }
    let (one, two) = tokio::join!(
        service.upload_file(a, &workspace.workspace_id, "race.txt", None, b"one"),
        service.upload_file(a, &workspace.workspace_id, "race.txt", None, b"two")
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert!(service
        .upload_file_stream(
            a,
            &workspace.workspace_id,
            "short.txt",
            None,
            10,
            &b"short"[..]
        )
        .await
        .is_err());
    assert!(service
        .upload_file_stream(
            a,
            &workspace.workspace_id,
            "large.txt",
            None,
            100 * 1024 * 1024 + 1,
            &b""[..]
        )
        .await
        .is_err());
    service
        .delete_file(a, &workspace.workspace_id, &first.file_id)
        .await?;
    assert_eq!(
        service.list_files(a, &workspace.workspace_id).await?.len(),
        1
    );
    drop(service);
    drop(store);
    let reopened = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let service = WorkspaceService::new(reopened, temp.path().join("users"))?;
    assert_eq!(
        service
            .read_file_version(a, &workspace.workspace_id, &first.file_id, 1)
            .await?,
        b"first"
    );
    assert_eq!(
        service
            .read_file_version(a, &workspace.workspace_id, &first.file_id, 2)
            .await?,
        b"second"
    );
    assert_eq!(second.sha256.len(), 64);
    Ok(())
}

#[tokio::test]
async fn quota_and_recovery_keep_retained_and_referenced_bytes() -> Result<()> {
    use zen_agent_domain::WorkspaceFileLimits;
    let temp = TempDir::new()?;
    let url = format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::RemoteHttp);
    let service = WorkspaceService::new(store, temp.path().join("users"))?.with_file_limits(
        WorkspaceFileLimits {
            file_bytes: 4,
            private_bytes: 8,
            project_bytes: 8,
        },
    )?;
    let workspace = service.ensure_default(&actor).await?;
    let first = service
        .upload_file(&actor, &workspace.workspace_id, "file", None, b"one")
        .await?;
    service
        .upload_file(&actor, &workspace.workspace_id, "file", Some(1), b"two")
        .await?;
    assert!(service
        .upload_file_stream(&actor, &workspace.workspace_id, "short", None, 2, &b"x"[..])
        .await
        .is_err());
    service
        .upload_file(&actor, &workspace.workspace_id, "other", None, b"xx")
        .await?;
    service
        .delete_file(&actor, &workspace.workspace_id, &first.file_id)
        .await?;
    assert!(service
        .upload_file(&actor, &workspace.workspace_id, "over", None, b"x")
        .await
        .unwrap_err()
        .to_string()
        .contains("quota_exceeded"));
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("INSERT INTO workspace_file_references(file_id,version,reference_kind,reference_id) VALUES(?,1,'session','test')").bind(&first.file_id).execute(&pool).await?;
    sqlx::query("UPDATE workspace_files SET deleted_at=unixepoch()-31*86400 WHERE file_id=?")
        .bind(&first.file_id)
        .execute(&pool)
        .await?;
    let bytes = temp.path().join("users/file-bytes");
    let orphan = bytes.join(uuid::Uuid::new_v4().to_string());
    let partial = bytes.join(format!("{}.part", uuid::Uuid::new_v4()));
    std::fs::write(&orphan, b"orphan")?;
    std::fs::write(&partial, b"partial")?;
    service.recover_file_storage().await?;
    assert!(!orphan.exists() && !partial.exists());
    assert_eq!(
        service
            .read_file_version(&actor, &workspace.workspace_id, &first.file_id, 1)
            .await?,
        b"one"
    );
    sqlx::query("DELETE FROM workspace_file_references")
        .execute(&pool)
        .await?;
    service.recover_file_storage().await?;
    assert!(service
        .read_file_version(&actor, &workspace.workspace_id, &first.file_id, 1)
        .await
        .is_err());
    service
        .upload_file(&actor, &workspace.workspace_id, "reclaimed", None, b"four")
        .await?;
    Ok(())
}
