use anyhow::Result;
use sha2::{Digest, Sha256};
use zen_agent_adapters::{scan_team_data, SqliteRuntimeStateStore, TeamDataScanSources};
use zen_agent_domain::{
    mobile_access::{OwnedSession, OwnerKey},
    OrgRole, TeamUser, UserId,
};
use zen_agent_ports::TeamIdentityStorePort;

#[tokio::test]
async fn scan_preserves_source_and_reports_ambiguous_owners() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let core = temp.path().join("runtime.db");
    let access = temp.path().join("access.db");
    let root = temp.path().join("files");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("retained.bin"), b"original file")?;
    let runtime_url = format!("sqlite://{}?mode=rwc", core.display());
    let store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
    let pool = sqlx::SqlitePool::connect(&runtime_url).await?;
    let mut ids = Vec::new();
    for name in ["A", "B"] {
        let id = UserId(uuid::Uuid::new_v4());
        store
            .create_user(&TeamUser {
                user_id: id,
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        ids.push(id);
    }
    let _access_store =
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access).await?;
    let access_pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", access.display())).await?;
    let owners = [
        OwnerKey::new("issuer", "same-subject", "one")?,
        OwnerKey::new("issuer", "same-subject", "two")?,
        OwnerKey::new("issuer", "conflict", "one")?,
    ];
    for (index, owner) in owners.iter().enumerate() {
        let session = OwnedSession {
            session_id: uuid::Uuid::new_v4().to_string(),
            owner: owner.clone(),
            title: None,
            created_at: time::OffsetDateTime::now_utc(),
        };
        sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
            .bind(format!("{:x}", Sha256::digest(serde_json::to_vec(owner)?)))
            .bind(&session.session_id)
            .bind(serde_json::to_string(&session)?)
            .execute(&access_pool)
            .await?;
        if index != 1 {
            let tuple = [owner.issuer(), owner.subject(), owner.instance_id()];
            sqlx::query("INSERT INTO team_user_identities(provider,external_user_id,user_id,created_at) VALUES('legacy_owner',?,?,datetime('now'))")
                .bind(serde_json::to_string(&tuple)?).bind(ids[0].0.to_string()).execute(&pool).await?;
            if index == 2 {
                // Different whitespace cannot make the same complete tuple uniquely owned.
                sqlx::query("INSERT INTO team_user_identities(provider,external_user_id,user_id,created_at) VALUES('legacy_owner',?,?,datetime('now'))")
                    .bind(serde_json::to_string_pretty(&tuple)?).bind(ids[1].0.to_string()).execute(&pool).await?;
            }
        }
    }
    let before_core = std::fs::read(&core)?;
    let before_access = std::fs::read(&access)?;
    let sources = TeamDataScanSources {
        runtime_database: core.clone(),
        access_database: Some(access.clone()),
        file_roots: vec![root.clone()],
    };
    let report = scan_team_data(&sources).await?;
    assert_eq!(report.owners.len(), 3);
    for (owner, expected) in owners.iter().zip(["proven", "unknown", "conflict"]) {
        let proof = report.owners.iter().find(|p| p.owner == *owner).unwrap();
        assert_eq!(proof.classification, expected);
        if expected == "proven" {
            assert_eq!(proof.target_users, vec![ids[0].0.to_string()]);
        }
    }
    assert_eq!(std::fs::read(&core)?, before_core);
    assert_eq!(std::fs::read(&access)?, before_access);
    assert_eq!(std::fs::read(root.join("retained.bin"))?, b"original file");
    assert_eq!(report.file_roots[0].files[0].bytes, 13);
    assert_eq!(
        report.file_roots[0].files[0].sha256,
        format!("{:x}", Sha256::digest(b"original file"))
    );
    assert!(report
        .databases
        .iter()
        .flat_map(|d| &d.tables)
        .any(|t| t.name == "outputs" && t.rows == Some(0)));
    let output = temp.path().join("report.json");
    report.write_new(&output)?;
    assert!(report.write_new(&output).is_err());
    let saved = std::fs::read(&output)?;
    assert!(serde_json::from_slice::<serde_json::Value>(&saved)?["databases"].is_array());
    let missing = TeamDataScanSources {
        runtime_database: temp.path().join("missing.db"),
        ..sources
    };
    assert!(scan_team_data(&missing).await.is_err());
    assert!(!missing.runtime_database.exists());
    Ok(())
}

#[tokio::test]
async fn migration_preserves_ids_and_resumes_after_interruption() -> Result<()> {
    use zen_agent_adapters::{TeamDataApplyGuard, TeamDataMapping};
    use zen_agent_domain::{
        mobile_access::{Artifact, VerifiedToolResult},
        ActorContext, ExecutionOrigin, SessionId, TaskId,
    };
    use zen_agent_ports::{
        mobile_access::{TeamAccessStorePort, TeamStoredResourceKind},
        SessionStorePort, TaskStorePort,
    };
    let temp = tempfile::tempdir()?;
    let upgrade = temp.path().join("upgrade");
    let backup = temp.path().join("backup");
    for root in [&upgrade, &backup] {
        std::fs::create_dir(root)?;
        std::fs::create_dir(root.join("files"))?;
    }
    let core = upgrade.join("runtime");
    let access = upgrade.join("access.db");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &core,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        core.join("runtime-v0200.sqlite3").display()
    ))
    .await?;
    let mut users = Vec::new();
    for role in [OrgRole::Admin, OrgRole::Member] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "test".into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        users.push(user);
    }
    let owner = OwnerKey::new("issuer", "proved", "instance")?;
    store
        .link_identity(
            &users[1].user_id,
            "legacy_owner",
            &serde_json::to_string(&[owner.issuer(), owner.subject(), owner.instance_id()])?,
        )
        .await?;
    let session = SessionId(uuid::Uuid::new_v4());
    let task = TaskId(uuid::Uuid::new_v4());
    let now =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    let session_directory = std::fs::canonicalize(upgrade.join("files"))?;
    sqlx::query("INSERT INTO sessions(session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at,authorization_root,working_directory) VALUES(?,'00000000-0000-0000-0000-000000000000','retained-workspace','IDLE',?,?,?,?)")
        .bind(session.0.to_string()).bind(&now).bind(&now).bind(session_directory.to_string_lossy().as_ref()).bind(session_directory.to_string_lossy().as_ref()).execute(&pool).await?;
    sqlx::query("INSERT INTO tasks(task_id,session_id,workspace_id,input_text,lifecycle_state,created_at,updated_at) VALUES(?,?,'retained-workspace','retained input','QUEUED',?,?)")
        .bind(task.0.to_string()).bind(session.0.to_string()).bind(&now).bind(&now).execute(&pool).await?;
    let project = uuid::Uuid::new_v4().to_string();
    let document = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO team_projects(project_id,name,created_at) VALUES(?,'retained project',?)",
    )
    .bind(&project)
    .bind(&now)
    .execute(&pool)
    .await?;
    sqlx::query("INSERT INTO project_documents(document_id,project_id,document_path,current_version) VALUES(?,?,'retained.txt',1)")
        .bind(&document).bind(&project).execute(&pool).await?;
    sqlx::query("INSERT INTO project_document_versions(document_id,version,blob_id,sha256,size,publisher_id,session_id) VALUES(?,1,'retained-blob',?,14,?,?)")
        .bind(&document).bind(format!("{:x}", Sha256::digest(b"retained bytes"))).bind(users[0].user_id.0.to_string()).bind(session.0.to_string()).execute(&pool).await?;
    let request = uuid::Uuid::new_v4().to_string();
    let grant = uuid::Uuid::new_v4().to_string();
    let digest = format!("sha256:{}", "a".repeat(64));
    sqlx::query("INSERT INTO scoped_approval_requests_v1(request_id,requested_execution_id,task_id,session_id,turn_id,tool_call_id,origin,operator_routing_identity,tool_name,tool_descriptor_digest,risk_classes_json,reason_codes_json,redacted_summary_json,backend_kind,execution_plan_digest,requested_scope,legal_scopes_json,policy_revision,lifecycle_state,expires_at,created_at,updated_at) VALUES(?,?,?,?,?,?,'REMOTE_HTTP','legacy','test.tool',?,'[]','[]','{}','DOCKER',?,'ONCE','[\"ONCE\"]','legacy','APPROVED','9999-01-01T00:00:00Z',?,?)")
        .bind(&request).bind(uuid::Uuid::new_v4().to_string()).bind(task.0.to_string()).bind(session.0.to_string()).bind(uuid::Uuid::new_v4().to_string()).bind(uuid::Uuid::new_v4().to_string()).bind(&digest).bind(&digest).bind(&now).bind(&now).execute(&pool).await?;
    sqlx::query("INSERT INTO approval_grants_v1(grant_id,source_request_id,grant_scope_digest,canonical_scope_json,grant_state,use_count,expires_at,created_at,updated_at) VALUES(?,?,?,'{}','ACTIVE',0,'9999-01-01T00:00:00Z',?,?)")
        .bind(&grant).bind(&request).bind(&digest).bind(&now).bind(&now).execute(&pool).await?;
    let access_store =
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access).await?;
    let access_pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", access.display())).await?;
    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&owner)?));
    let old = OwnedSession {
        session_id: session.0.to_string(),
        owner: owner.clone(),
        title: None,
        created_at: time::OffsetDateTime::now_utc(),
    };
    sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
        .bind(&hash)
        .bind(&old.session_id)
        .bind(serde_json::to_string(&old)?)
        .execute(&access_pool)
        .await?;
    let mut bodies = Vec::new();
    for id in ["first", "second"] {
        let artifact = Artifact {
            id: id.into(),
            owner: owner.clone(),
            source_result_id: format!("result-{id}"),
            binding_id: "retained".into(),
            title: None,
            content: VerifiedToolResult {
                payload: serde_json::json!({"private":"retained"}),
                schema_digest: digest.clone(),
                binding_revision: "1".into(),
                mcp_bytes: 10,
                executor_bytes: 10,
            },
            input_digest: digest.clone(),
            created_at: time::OffsetDateTime::now_utc(),
        };
        let body = serde_json::to_string(&artifact)?;
        sqlx::query(
            "INSERT INTO artifacts(owner,id,source_result_id,kind,body) VALUES(?,?,?,'json',?)",
        )
        .bind(&hash)
        .bind(id)
        .bind(&artifact.source_result_id)
        .bind(&body)
        .execute(&access_pool)
        .await?;
        bodies.push(body);
    }
    std::fs::write(upgrade.join("files/retained.bin"), b"retained bytes")?;
    std::fs::write(backup.join("files/retained.bin"), b"retained bytes")?;
    std::fs::create_dir(backup.join("runtime"))?;
    // SQLite snapshot export for this stopped fixture, including committed WAL.
    sqlx::query("VACUUM main INTO ?")
        .bind(
            backup
                .join("runtime/runtime-v0200.sqlite3")
                .to_string_lossy()
                .as_ref(),
        )
        .execute(&pool)
        .await?;
    sqlx::query("VACUUM main INTO ?")
        .bind(backup.join("access.db").to_string_lossy().as_ref())
        .execute(&access_pool)
        .await?;
    std::fs::copy(
        core.join("epoch-v0200.json"),
        backup.join("runtime/epoch-v0200.json"),
    )?;
    let sources = TeamDataScanSources {
        runtime_database: core.clone(),
        access_database: Some(access.clone()),
        file_roots: vec![upgrade.join("files"), core.clone()],
    };
    let backup_sources = TeamDataScanSources {
        runtime_database: backup.join("runtime"),
        access_database: Some(backup.join("access.db")),
        file_roots: vec![backup.join("files"), backup.join("runtime")],
    };
    let report = scan_team_data(&sources).await?;
    let guard = TeamDataApplyGuard {
        upgrade_root: upgrade.clone(),
        backup_root: backup.clone(),
        backup_report: zen_agent_adapters::scan_team_data_backup(
            &backup_sources,
            &upgrade,
            &backup,
        )
        .await?,
        backup_sources,
    };
    let admin = ActorContext::from_verified(&users[0], ExecutionOrigin::LocalInteractive);
    store
        .stage_team_data_proposals(
            &admin,
            &sources,
            &report,
            &TeamDataMapping { items: vec![] },
        )
        .await?;
    // Re-staging remains idempotent even though audit/login metadata changes WAL bytes.
    store
        .stage_team_data_proposals(
            &admin,
            &sources,
            &report,
            &TeamDataMapping { items: vec![] },
        )
        .await?;
    let invalid_guard = TeamDataApplyGuard {
        upgrade_root: backup.clone(),
        backup_root: backup.clone(),
        backup_report: guard.backup_report.clone(),
        backup_sources: guard.backup_sources.clone(),
    };
    let unresolved: Vec<(String, String)> = sqlx::query_as(
        "SELECT source_table,reason FROM team_data_migration_issues WHERE state!='proven'",
    )
    .fetch_all(&pool)
    .await?;
    assert!(
        unresolved.is_empty(),
        "unexpected proposal states: {unresolved:?}; scan classifications: {:?}",
        report
            .items
            .iter()
            .map(|i| (&i.table, &i.classification, &i.target_user_id))
            .collect::<Vec<_>>()
    );
    assert!(store
        .apply_team_data(&sources, &report, &invalid_guard)
        .await
        .is_err());
    sqlx::raw_sql("CREATE TRIGGER fail_second_migration BEFORE UPDATE OF user_id ON artifacts WHEN NEW.id='second' AND NEW.user_id IS NOT NULL BEGIN SELECT RAISE(ABORT,'planned interruption'); END;").execute(&access_pool).await?;
    assert!(store
        .apply_team_data(&sources, &report, &guard)
        .await
        .is_err());
    let first: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM artifacts WHERE id='first'")
            .fetch_one(&access_pool)
            .await?;
    assert_eq!(first, Some(users[1].user_id.0.to_string()));
    assert!(access_store
        .team_resource(&users[1].user_id, TeamStoredResourceKind::Artifact, "first")
        .await?
        .is_none());
    assert!(store
        .get_session_for_owner(&users[1].user_id, &session)
        .await?
        .is_none());
    assert!(!SqliteRuntimeStateStore::inspect_team_open_gate(&core)
        .await?
        .data_ready());
    sqlx::query("DROP TRIGGER fail_second_migration")
        .execute(&access_pool)
        .await?;
    let original_guard: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='tasks_execution_immutable'",
    )
    .fetch_one(&pool)
    .await?;
    sqlx::raw_sql("CREATE TRIGGER fail_core_migration BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.data.apply' AND NEW.execution_status='complete' BEGIN SELECT RAISE(ABORT,'planned core interruption'); END;").execute(&pool).await?;
    assert!(store
        .apply_team_data(&sources, &report, &guard)
        .await
        .is_err());
    let rolled_back_guard: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='tasks_execution_immutable'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(rolled_back_guard, original_guard);
    let rolled_back_owner: String =
        sqlx::query_scalar("SELECT owner_id FROM tasks WHERE task_id=?")
            .bind(task.0.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(rolled_back_owner, "00000000-0000-0000-0000-000000000000");
    sqlx::query("DROP TRIGGER fail_core_migration")
        .execute(&pool)
        .await?;
    store.apply_team_data(&sources, &report, &guard).await?;
    store.apply_team_data(&sources, &report, &guard).await?;
    let restored_guard: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='tasks_execution_immutable'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(restored_guard, original_guard);
    assert!(sqlx::query("UPDATE tasks SET owner_id=? WHERE task_id=?")
        .bind(users[0].user_id.0.to_string())
        .bind(task.0.to_string())
        .execute(&pool)
        .await
        .is_err());
    let shared_project: String =
        sqlx::query_scalar("SELECT project_id FROM project_documents WHERE document_id=?")
            .bind(&document)
            .fetch_one(&pool)
            .await?;
    let publisher: String = sqlx::query_scalar(
        "SELECT publisher_id FROM project_document_versions WHERE document_id=?",
    )
    .bind(&document)
    .fetch_one(&pool)
    .await?;
    assert_eq!(shared_project, project);
    assert_eq!(publisher, users[0].user_id.0.to_string());
    assert_eq!(
        store
            .get_session_for_owner(&users[1].user_id, &session)
            .await?
            .unwrap()
            .workspace_id,
        "retained-workspace"
    );
    let migrated = store
        .get_task_for_owner(&users[1].user_id, &task)
        .await?
        .unwrap();
    assert_eq!(migrated.input_text, "retained input");
    assert_eq!(
        migrated.lifecycle_state,
        zen_agent_domain::TaskLifecycleState::Canceled
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT lifecycle_state FROM scoped_approval_requests_v1 WHERE request_id=?"
        )
        .bind(&request)
        .fetch_one(&pool)
        .await?,
        "STALE"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT grant_state FROM approval_grants_v1 WHERE grant_id=?"
        )
        .bind(&grant)
        .fetch_one(&pool)
        .await?,
        "REVOKED"
    );
    for (id, body) in ["first", "second"].iter().zip(&bodies) {
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT body FROM artifacts WHERE id=?")
                .bind(id)
                .fetch_one(&access_pool)
                .await?,
            *body
        );
        assert!(access_store
            .team_resource(&users[1].user_id, TeamStoredResourceKind::Artifact, id)
            .await?
            .is_some());
        assert!(access_store
            .team_resource(&users[0].user_id, TeamStoredResourceKind::Artifact, id)
            .await?
            .is_none());
    }
    assert_eq!(
        std::fs::read(upgrade.join("files/retained.bin"))?,
        b"retained bytes"
    );
    assert_eq!(
        std::fs::read(backup.join("files/retained.bin"))?,
        b"retained bytes"
    );
    assert!(SqliteRuntimeStateStore::inspect_team_open_gate(&core)
        .await?
        .data_ready());
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM team_workspaces WHERE owner_id=? AND is_default=1"
        )
        .bind(users[1].user_id.0.to_string())
        .fetch_one(&pool)
        .await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn claim_requires_target_confirmation_and_keeps_unknown_hidden() -> Result<()> {
    use zen_agent_adapters::{TeamDataMapping, TeamDataMappingItem};
    use zen_agent_domain::{ActorContext, ExecutionOrigin, SessionId};
    use zen_agent_ports::SessionStorePort;
    let temp = tempfile::tempdir()?;
    let upgrade = temp.path().join("upgrade");
    let backup = temp.path().join("backup");
    std::fs::create_dir(&upgrade)?;
    std::fs::create_dir(&backup)?;
    std::fs::create_dir(upgrade.join("files"))?;
    std::fs::create_dir(backup.join("files"))?;
    let core = upgrade.join("runtime");
    let access = upgrade.join("access.db");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &core,
        zen_agent_domain::ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let url = format!("sqlite://{}", core.join("runtime-v0200.sqlite3").display());
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let mut users = Vec::new();
    for role in [OrgRole::Admin, OrgRole::Member, OrgRole::Member] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "test".into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        users.push(user);
    }
    let actors = users
        .iter()
        .map(|u| ActorContext::from_verified(u, ExecutionOrigin::RemoteHttp))
        .collect::<Vec<_>>();
    let session = SessionId(uuid::Uuid::new_v4());
    let now =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    let directory = std::fs::canonicalize(upgrade.join("files"))?;
    sqlx::query("INSERT INTO sessions(session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at,authorization_root,working_directory) VALUES(?,'00000000-0000-0000-0000-000000000000','legacy','IDLE',?,?,?,?)")
        .bind(session.0.to_string()).bind(&now).bind(&now).bind(directory.to_string_lossy().as_ref()).bind(directory.to_string_lossy().as_ref()).execute(&pool).await?;
    let _access_store =
        zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore::connect(&access).await?;
    let access_pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", access.display())).await?;
    let owner = OwnerKey::new("issuer", "unmapped", "instance")?;
    let old = OwnedSession {
        session_id: session.0.to_string(),
        owner: owner.clone(),
        title: Some("private title".into()),
        created_at: time::OffsetDateTime::now_utc(),
    };
    sqlx::query("INSERT INTO session_owners(owner,session_id,body) VALUES(?,?,?)")
        .bind(format!("{:x}", Sha256::digest(serde_json::to_vec(&owner)?)))
        .bind(&old.session_id)
        .bind(serde_json::to_string(&old)?)
        .execute(&access_pool)
        .await?;
    let sources = TeamDataScanSources {
        runtime_database: core.clone(),
        access_database: Some(access),
        file_roots: vec![],
    };
    let report = scan_team_data(&sources).await?;
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let item = report
        .items
        .iter()
        .find(|i| i.table == "session_owners")
        .unwrap();
    let mut mapping = TeamDataMapping {
        items: vec![TeamDataMappingItem {
            source_item_id: item.source_item_id.clone(),
            target_user_id: users[1].user_id,
        }],
    };
    assert!(store
        .stage_team_data_proposals(&actors[1], &sources, &report, &mapping)
        .await
        .is_err());
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    let claims = store.data_claims(&actors[1], None, 50).await?;
    assert_eq!(claims.items.len(), 1);
    let claim = &claims.items[0];
    assert_eq!(claim.item_count, 2);
    assert!(!claim.confirmed);
    let serialized = serde_json::to_string(claim)?;
    assert!(
        !serialized.contains("private title")
            && !serialized.contains("unmapped")
            && !serialized.contains("runtime.db")
    );
    assert!(store
        .data_claims(&actors[0], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .data_claims(&actors[2], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .confirm_data_claim(&actors[0], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(store
        .confirm_data_claim(&actors[2], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &"0".repeat(64))
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[1].user_id, &session)
        .await?
        .is_none());
    assert!(!SqliteRuntimeStateStore::inspect_team_open_gate(&core)
        .await?
        .data_ready());
    // Audit failure must roll back confirmation as well.
    sqlx::raw_sql("CREATE TRIGGER reject_claim_audit BEFORE INSERT ON team_audit_events WHEN NEW.reason_code='team.data.confirm' BEGIN SELECT RAISE(ABORT,'test interruption'); END;").execute(&pool).await?;
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    assert!(!store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    sqlx::query("DROP TRIGGER reject_claim_audit")
        .execute(&pool)
        .await?;
    store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await?;
    assert!(store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    // Same proposal is idempotent; changing the target invalidates the old confirmation.
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    assert!(store.data_claims(&actors[1], None, 50).await?.items[0].confirmed);
    mapping.items[0].target_user_id = users[2].user_id;
    store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await?;
    assert!(store
        .data_claims(&actors[1], None, 50)
        .await?
        .items
        .is_empty());
    assert!(store
        .confirm_data_claim(&actors[1], &claim.claim_id, &claim.source_sha256)
        .await
        .is_err());
    let replacement = store
        .data_claims(&actors[2], None, 50)
        .await?
        .items
        .remove(0);
    assert_ne!(replacement.claim_id, claim.claim_id);
    assert!(!replacement.confirmed);
    store.set_user_enabled(&users[2].user_id, false).await?;
    assert!(store
        .confirm_data_claim(
            &actors[2],
            &replacement.claim_id,
            &replacement.source_sha256
        )
        .await
        .is_err());
    store.set_user_enabled(&users[2].user_id, true).await?;
    sqlx::query("UPDATE team_data_migration_issues SET expires_at=0")
        .execute(&pool)
        .await?;
    assert!(store
        .confirm_data_claim(
            &actors[2],
            &replacement.claim_id,
            &replacement.source_sha256
        )
        .await
        .is_err());
    // A source mutation cannot be staged under an obsolete report.
    sqlx::query("UPDATE session_owners SET body=json_set(body,'$.title','changed')")
        .execute(&access_pool)
        .await?;
    assert!(store
        .stage_team_data_proposals(&actors[0], &sources, &report, &mapping)
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[2].user_id, &session)
        .await?
        .is_none());
    // A fresh proposal still cannot apply until the authenticated target confirms.
    let fresh = scan_team_data(&sources).await?;
    std::fs::create_dir(backup.join("runtime"))?;
    sqlx::query("VACUUM main INTO ?")
        .bind(
            backup
                .join("runtime/runtime-v0200.sqlite3")
                .to_string_lossy()
                .as_ref(),
        )
        .execute(&pool)
        .await?;
    sqlx::query("VACUUM main INTO ?")
        .bind(backup.join("access.db").to_string_lossy().as_ref())
        .execute(&access_pool)
        .await?;
    std::fs::copy(
        core.join("epoch-v0200.json"),
        backup.join("runtime/epoch-v0200.json"),
    )?;
    let backup_sources = TeamDataScanSources {
        runtime_database: backup.join("runtime"),
        access_database: Some(backup.join("access.db")),
        file_roots: vec![],
    };
    let guard = zen_agent_adapters::TeamDataApplyGuard {
        upgrade_root: upgrade.clone(),
        backup_root: backup.clone(),
        backup_report: zen_agent_adapters::scan_team_data_backup(
            &backup_sources,
            &upgrade,
            &backup,
        )
        .await?,
        backup_sources,
    };
    store
        .stage_team_data_proposals(&actors[0], &sources, &fresh, &mapping)
        .await?;
    assert!(store
        .apply_team_data(&sources, &fresh, &guard)
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[2].user_id, &session)
        .await?
        .is_none());
    let pending = store
        .data_claims(&actors[2], None, 50)
        .await?
        .items
        .remove(0);
    store
        .confirm_data_claim(&actors[2], &pending.claim_id, &pending.source_sha256)
        .await?;
    // A changed authoritative identity mapping invalidates an earlier claim.
    let tuple = serde_json::to_string(&[owner.issuer(), owner.subject(), owner.instance_id()])?;
    store
        .link_identity(&users[1].user_id, "legacy_owner", &tuple)
        .await?;
    assert!(store
        .apply_team_data(&sources, &fresh, &guard)
        .await
        .is_err());
    assert!(store
        .get_session_for_owner(&users[2].user_id, &session)
        .await?
        .is_none());
    sqlx::query(
        "DELETE FROM team_user_identities WHERE provider='legacy_owner' AND external_user_id=?",
    )
    .bind(&tuple)
    .execute(&pool)
    .await?;
    store.apply_team_data(&sources, &fresh, &guard).await?;
    assert_eq!(
        store
            .get_session_for_owner(&users[2].user_id, &session)
            .await?
            .unwrap()
            .session_id,
        session
    );
    assert!(store
        .get_session_for_owner(&users[1].user_id, &session)
        .await?
        .is_none());
    assert!(SqliteRuntimeStateStore::inspect_team_open_gate(&core)
        .await?
        .data_ready());
    Ok(())
}
