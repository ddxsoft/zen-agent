use time::format_description::well_known::Rfc3339;

use crate::{
    ListWorkbenchMemoriesInput, MemoryOnDemandRecallInput, RememberWorkbenchMemoryInput,
    RuntimeTestBuilder,
};

fn workspace_memory(
    title: &str,
    content: &str,
    authority_level: Option<&str>,
    external_scope: Option<&str>,
) -> RememberWorkbenchMemoryInput {
    RememberWorkbenchMemoryInput {
        scope: "WORKSPACE".to_owned(),
        workspace_id: None,
        session_id: None,
        title: title.to_owned(),
        content: content.to_owned(),
        authority_level: authority_level.map(str::to_owned),
        external_scope: external_scope.map(str::to_owned),
    }
}

#[tokio::test]
async fn memory_workbench_create_list_recall_and_delete_enforces_external_scope_authority_and_timestamps(
) {
    let app = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");
    let session = app.session().start_session().await.expect("session");
    let session_id = session.session_id.clone();

    let scoped_a = app
        .remember_workbench_memory(workspace_memory(
            "Scoped A",
            "alphaonly body",
            Some("verified_snapshot"),
            Some("project:a"),
        ))
        .await
        .expect("create scoped a");
    assert_eq!(scoped_a.scope, "WORKSPACE");
    assert_eq!(scoped_a.authority_level, "verified_snapshot");
    assert_eq!(scoped_a.external_scope.as_deref(), Some("project:a"));
    assert!(!scoped_a.created_at.is_empty());
    assert!(!scoped_a.updated_at.is_empty());
    time::OffsetDateTime::parse(&scoped_a.created_at, &Rfc3339)
        .expect("created_at must be RFC3339");
    time::OffsetDateTime::parse(&scoped_a.updated_at, &Rfc3339)
        .expect("updated_at must be RFC3339");

    let scoped_b = app
        .remember_workbench_memory(workspace_memory(
            "Scoped B",
            "betaonly body",
            Some("advisory_preference"),
            Some("project:b"),
        ))
        .await
        .expect("create scoped b");
    assert_eq!(scoped_b.authority_level, "advisory_preference");

    let unscoped = app
        .remember_workbench_memory(workspace_memory(
            "Unscoped",
            "gammaonly body",
            None,
            None,
        ))
        .await
        .expect("create unscoped");
    assert_eq!(unscoped.external_scope, None);

    let user_memory = app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: "USER".to_owned(),
            workspace_id: None,
            session_id: None,
            title: "User pref".to_owned(),
            content: "user only body".to_owned(),
            authority_level: None,
            external_scope: None,
        })
        .await
        .expect("create user memory");
    assert_eq!(user_memory.scope, "USER");
    assert_eq!(user_memory.workspace_id, None);

    let session_memory = app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: "SESSION".to_owned(),
            workspace_id: None,
            session_id: Some(session_id.clone()),
            title: "Session memory".to_owned(),
            content: "delta session body".to_owned(),
            authority_level: Some("verified_snapshot".to_owned()),
            external_scope: Some("project:a".to_owned()),
        })
        .await
        .expect("create session memory");
    assert_eq!(session_memory.scope, "SESSION");
    assert_eq!(session_memory.session_id.as_deref(), Some(session_id.as_str()));

    let unscoped_list = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: None,
            external_scope: None,
            limit: 50,
        })
        .await
        .expect("list unscoped");
    assert!(!unscoped_list.truncated);
    assert!(
        unscoped_list.items.iter().all(|item| item.external_scope.is_none()),
        "{:?}",
        unscoped_list.items
    );
    assert!(unscoped_list
        .items
        .iter()
        .any(|item| item.memory_id == unscoped.memory_id));
    assert!(!unscoped_list
        .items
        .iter()
        .any(|item| item.memory_id == scoped_a.memory_id));

    let scoped_list = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: None,
            external_scope: Some("project:a".to_owned()),
            limit: 50,
        })
        .await
        .expect("list scoped a");
    let scoped_ids: Vec<&str> = scoped_list.items.iter().map(|i| i.memory_id.as_str()).collect();
    assert!(scoped_ids.contains(&scoped_a.memory_id.as_str()));
    assert!(scoped_ids.contains(&unscoped.memory_id.as_str()));
    assert!(!scoped_ids.contains(&scoped_b.memory_id.as_str()));
    assert!(!scoped_ids.contains(&session_memory.memory_id.as_str()));

    let truncated_list = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: None,
            external_scope: None,
            limit: 1,
        })
        .await
        .expect("truncated unscoped list");
    assert_eq!(truncated_list.items.len(), 1);
    assert!(truncated_list.truncated);

    let session_list = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: Some(session_id.clone()),
            scope: Some("SESSION".to_owned()),
            external_scope: Some("project:a".to_owned()),
            limit: 50,
        })
        .await
        .expect("list session scoped");
    assert_eq!(session_list.items.len(), 1);
    assert_eq!(session_list.items[0].memory_id, session_memory.memory_id);

    let missing_session_scope = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: Some("SESSION".to_owned()),
            external_scope: None,
            limit: 50,
        })
        .await
        .expect_err("SESSION scope requires session_id");
    assert!(
        missing_session_scope.to_string().contains("invalid"),
        "{missing_session_scope}"
    );

    let recall_a = app
        .recall_workbench_memory(MemoryOnDemandRecallInput {
            workspace_id: crate::build_bootstrap_workspace().0,
            session_id: None,
            query_text: "alphaonly".to_owned(),
            scopes: vec!["WORKSPACE".to_owned()],
            limit: 10,
            min_score: None,
            char_budget: 4096,
            external_scope: Some("project:a".to_owned()),
        })
        .await
        .expect("recall project a");
    let citation_ids: Vec<&str> = recall_a
        .citations
        .iter()
        .map(|citation| citation.memory_id.as_str())
        .collect();
    assert!(
        citation_ids.contains(&scoped_a.memory_id.as_str()),
        "{recall_a:?}"
    );
    assert!(
        !citation_ids.contains(&scoped_b.memory_id.as_str()),
        "{recall_a:?}"
    );

    let recall_b_for_alpha = app
        .recall_workbench_memory(MemoryOnDemandRecallInput {
            workspace_id: crate::build_bootstrap_workspace().0,
            session_id: None,
            query_text: "alphaonly".to_owned(),
            scopes: vec!["WORKSPACE".to_owned()],
            limit: 10,
            min_score: None,
            char_budget: 4096,
            external_scope: Some("project:b".to_owned()),
        })
        .await
        .expect("recall project b");
    assert!(recall_b_for_alpha.citations.is_empty(), "{recall_b_for_alpha:?}");

    let mut default_workspace_input =
        workspace_memory("Other workspace", "other body", None, None);
    default_workspace_input.workspace_id = Some(crate::build_bootstrap_workspace().0);
    let other_workspace = app
        .memory()
        .remember_memory_with_metadata(default_workspace_input)
        .await
        .expect("create in default via service");
    assert_eq!(other_workspace.scope, "WORKSPACE");
    let foreign_memory = {
        let mut input = workspace_memory("Foreign", "foreign body", None, None);
        input.workspace_id = Some("other-workspace".to_owned());
        app.memory()
            .remember_memory_with_metadata(input)
            .await
            .expect("create foreign workspace memory")
    };
    let cross_delete = app
        .delete_workbench_memory(foreign_memory.memory_id.clone())
        .await
        .expect_err("cross-workspace delete must fail");
    assert!(
        cross_delete.to_string().contains("not_found"),
        "{cross_delete}"
    );

    assert!(app
        .delete_workbench_memory(scoped_a.memory_id.clone())
        .await
        .expect("delete scoped a"));
    let after_delete = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: None,
            external_scope: Some("project:a".to_owned()),
            limit: 50,
        })
        .await
        .expect("list after delete");
    assert!(!after_delete
        .items
        .iter()
        .any(|item| item.memory_id == scoped_a.memory_id));
    let recall_after_delete = app
        .recall_workbench_memory(MemoryOnDemandRecallInput {
            workspace_id: crate::build_bootstrap_workspace().0,
            session_id: None,
            query_text: "alphaonly".to_owned(),
            scopes: vec!["WORKSPACE".to_owned()],
            limit: 10,
            min_score: None,
            char_budget: 4096,
            external_scope: Some("project:a".to_owned()),
        })
        .await
        .expect("recall after delete");
    assert!(recall_after_delete.citations.is_empty());

    let invalid_delete = app
        .delete_workbench_memory("not-a-uuid".to_owned())
        .await
        .expect_err("invalid uuid must fail");
    assert!(invalid_delete.to_string().contains("invalid"), "{invalid_delete}");

    assert!(app
        .delete_workbench_memory(user_memory.memory_id.clone())
        .await
        .expect("delete user memory"));
    assert!(app
        .delete_workbench_memory(session_memory.memory_id.clone())
        .await
        .expect("delete session memory"));
}

#[tokio::test]
async fn memory_workbench_rejects_team_enforced_invalid_scope_and_oversized_fields() {
    let app = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");

    let invalid_scope = app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: "GLOBAL".to_owned(),
            workspace_id: None,
            session_id: None,
            title: "Title".to_owned(),
            content: "Content".to_owned(),
            authority_level: None,
            external_scope: None,
        })
        .await
        .expect_err("invalid scope");
    assert!(invalid_scope.to_string().contains("invalid"), "{invalid_scope}");

    let invalid_external = app
        .remember_workbench_memory(workspace_memory(
            "Title",
            "Content",
            None,
            Some("../Bad Scope"),
        ))
        .await
        .expect_err("invalid external scope");
    assert!(
        invalid_external.to_string().contains("invalid"),
        "{invalid_external}"
    );

    let oversized_title = app
        .remember_workbench_memory(workspace_memory(
            &"t".repeat(201),
            "Content",
            None,
            None,
        ))
        .await
        .expect_err("title too long");
    assert!(
        oversized_title.to_string().contains("invalid"),
        "{oversized_title}"
    );

    let oversized_content = app
        .remember_workbench_memory(workspace_memory(
            "Title",
            &"c".repeat(8193),
            None,
            None,
        ))
        .await
        .expect_err("content too long");
    assert!(
        oversized_content.to_string().contains("invalid"),
        "{oversized_content}"
    );

    let session_missing_id = app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: "SESSION".to_owned(),
            workspace_id: None,
            session_id: None,
            title: "Title".to_owned(),
            content: "Content".to_owned(),
            authority_level: None,
            external_scope: None,
        })
        .await
        .expect_err("SESSION requires session_id");
    assert!(
        session_missing_id.to_string().contains("invalid"),
        "{session_missing_id}"
    );

    let invalid_authority = app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: "WORKSPACE".to_owned(),
            workspace_id: None,
            session_id: None,
            title: "Title".to_owned(),
            content: "Content".to_owned(),
            authority_level: Some("trusted".to_owned()),
            external_scope: None,
        })
        .await
        .expect_err("invalid authority level");
    assert!(
        invalid_authority.to_string().contains("invalid"),
        "{invalid_authority}"
    );

    let invalid_list_scope = app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: Some("ALL".to_owned()),
            external_scope: None,
            limit: 50,
        })
        .await
        .expect_err("invalid list scope");
    assert!(
        invalid_list_scope.to_string().contains("invalid"),
        "{invalid_list_scope}"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let team_db = dir.path().join("team/runtime.sqlite3");
    std::fs::create_dir_all(team_db.parent().expect("team db parent")).expect("team db dir");
    let team_policy = dir.path().join("team-risk-policy.toml");
    std::fs::write(
        &team_policy,
        "schema_revision = 1\n\n[risk]\nread_workspace = \"allow\"\nwrite_workspace = \"allow\"\nexecute_process = \"approve_session\"\nexternal_mutation = \"approve_once\"\nsensitive_shared = \"approve_maintainer\"\n",
    )
    .expect("team policy");
    let team_url = format!(
        "sqlite://{}",
        team_db.to_string_lossy().replace('\\', "/")
    );
    let team_workspace = dir.path().join("team-workspace");
    std::fs::create_dir_all(&team_workspace).expect("team workspace");
    let team_app = crate::RuntimeBuilder::sqlite_defaults()
        .with_database_url(team_url)
        .with_workspace_root(team_workspace)
        .with_team_enforced(true)
        .with_team_risk_policy_path(team_policy)
        .build()
        .await
        .expect("team app");
    let team_error = team_app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: None,
            session_id: None,
            scope: None,
            external_scope: None,
            limit: 50,
        })
        .await
        .expect_err("team enforced must reject workbench memory listing");
    assert!(
        team_error.to_string().contains("team_edition_denied"),
        "{team_error}"
    );
    let team_remember = team_app
        .remember_workbench_memory(workspace_memory("Title", "Content", None, None))
        .await
        .expect_err("team enforced must reject workbench memory remember");
    assert!(
        team_remember.to_string().contains("team_edition_denied"),
        "{team_remember}"
    );
    let team_delete = team_app
        .delete_workbench_memory("00000000-0000-0000-0000-000000000000".to_owned())
        .await
        .expect_err("team enforced must reject workbench memory delete");
    assert!(
        team_delete.to_string().contains("team_edition_denied"),
        "{team_delete}"
    );
}
